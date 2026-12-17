// SPDX-License-Identifier: GPL-3.0-or-later
//! Air-Gap mode. ON (the default) blocks every outbound request, except while a [`Lift`] for a
//! network action the user clicked is alive. OFF allows one starting host per
//! purpose, plus one redirect target each: `*.hf.co` for model downloads, the GitHub release asset
//! host for update checks.

use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};

use tokio::sync::watch;

use super::error::SecurityError;
use crate::brand;
use crate::storage::db::Db;
use crate::storage::error::StorageError;

const SETTING: &str = "airgap_enabled";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NetPurpose {
    ModelDownload,
    UpdateCheck,
}

impl NetPurpose {
    pub const ALL: [Self; 2] = [Self::ModelDownload, Self::UpdateCheck];

    /// The one host a request for this purpose starts at. Compared exactly, so subdomains do not match.
    pub fn host(self) -> &'static str {
        match self {
            Self::ModelDownload => "huggingface.co",
            Self::UpdateCheck => {
                let rest = brand::UPDATE_MANIFEST_URL
                    .split_once("://")
                    .map_or("", |(_, r)| r);
                rest.split('/').next().unwrap_or(rest)
            }
        }
    }
}

/// Where a request is in its redirect chain.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hop {
    First,
    Redirect,
}

/// GitHub serves release downloads from `github.com` by redirect to this host (ADR-022).
const RELEASE_ASSET_HOST: &str = "release-assets.githubusercontent.com";

impl NetPurpose {
    /// Model weights redirect from `huggingface.co` to a regional `*.hf.co` CDN host (ADR-017),
    /// and release files from `github.com` to `RELEASE_ASSET_HOST` (ADR-022). Only a redirect may
    /// reach those hosts; the first request must go to `host()`.
    fn allows(self, host: &str, hop: Hop) -> bool {
        let host = host.to_ascii_lowercase();
        host == self.host()
            || (hop == Hop::Redirect
                && match self {
                    Self::ModelDownload => host
                        .strip_suffix(".hf.co")
                        .is_some_and(|sub| !sub.is_empty()),
                    Self::UpdateCheck => host == RELEASE_ASSET_HOST,
                })
    }
}

pub struct AirGapGuard {
    /// The mode. Requests subscribe to it so that turning ON cancels them.
    on: watch::Sender<bool>,
    /// Serializes `set_enabled`, `lift`, and the end of a lift, so the DB row and memory always
    /// end on the same toggle. Holds the number of live [`Lift`]s.
    toggle: Mutex<usize>,
    /// Requests between `begin` and the drop of their `InFlight`.
    in_flight: Mutex<usize>,
    drained: Condvar,
}

/// Air-Gap lifted for one network action; see [`AirGapGuard::lift`].
pub struct Lift<'a> {
    guard: &'a AirGapGuard,
    db: &'a Db,
}

impl Drop for Lift<'_> {
    /// The last lift puts the saved mode back, so a toggle made meanwhile wins. An unreadable
    /// setting means ON, as in [`AirGapGuard::load`].
    fn drop(&mut self) {
        let mut lifts = lock(&self.guard.toggle);
        *lifts -= 1;
        if *lifts == 0 {
            self.guard.store(AirGapGuard::saved_on(self.db));
        }
    }
}

/// A request that passed the guard. Dropping it lets a pending `set_enabled(true)` return.
pub struct InFlight<'a>(&'a AirGapGuard);

impl Drop for InFlight<'_> {
    fn drop(&mut self) {
        *lock(&self.0.in_flight) -= 1;
        self.0.drained.notify_all();
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    // Nothing panics while these are held, and the data stays valid if something did.
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl AirGapGuard {
    /// A missing or unreadable setting means ON.
    pub fn load(db: &Db) -> Result<Self, StorageError> {
        let enabled = db.setting(SETTING)?.as_deref() != Some("0");
        Ok(Self {
            on: watch::Sender::new(enabled),
            toggle: Mutex::new(0),
            in_flight: Mutex::new(0),
            drained: Condvar::new(),
        })
    }

    /// The mode the user saved, which a [`Lift`] never changes. Decides whether a link opens
    /// the browser or shows its QR code. An unreadable setting means ON.
    pub fn saved_on(db: &Db) -> bool {
        db.setting(SETTING).ok().flatten().as_deref() != Some("0")
    }

    pub fn is_enabled(&self) -> bool {
        *self.on.borrow()
    }

    /// Persists first, so a failed write leaves the current mode in force. The write reaches the
    /// drive before memory changes, so the mode the user was told survives a power loss.
    /// Turning ON returns only after every in-flight request has been cancelled or has finished,
    /// so once the caller sees Ok, no request leaves until Air-Gap is turned OFF again.
    pub fn set_enabled(&self, db: &Db, on: bool) -> Result<(), StorageError> {
        let _toggle = lock(&self.toggle);
        db.set_setting_durable(SETTING, if on { "1" } else { "0" })?;
        self.store(on);
        Ok(())
    }

    /// Turns Air-Gap OFF in memory only, for one network action the user clicked. Nothing is
    /// saved, so a crash before the [`Lift`] drops relaunches with the saved mode. Lifts overlap:
    /// the saved mode returns when the last one drops, so one ending never cancels another.
    pub fn lift<'a>(&'a self, db: &'a Db) -> Lift<'a> {
        let mut lifts = lock(&self.toggle);
        *lifts += 1;
        self.on.send_replace(false);
        Lift { guard: self, db }
    }

    /// Turning ON returns once every in-flight request has been cancelled or has finished.
    fn store(&self, on: bool) {
        self.on.send_replace(on);
        if on {
            let mut n = lock(&self.in_flight);
            while *n > 0 {
                n = self.drained.wait(n).unwrap_or_else(PoisonError::into_inner);
            }
        }
    }

    /// Registers the request, then checks it. Registering first is what lets `set_enabled(true)`
    /// wait for every request that could have seen OFF. The caller must keep driving the request
    /// to completion or drop it, and must race it against `turned_on`.
    pub fn begin(
        &self,
        purpose: NetPurpose,
        host: &str,
        hop: Hop,
    ) -> Result<InFlight<'_>, SecurityError> {
        *lock(&self.in_flight) += 1;
        let req = InFlight(self);
        self.check(purpose, host, hop)?;
        Ok(req)
    }

    /// Resolves once Air-Gap is ON.
    pub async fn turned_on(&self) {
        // Err only if the sender is dropped, which cannot happen while `self` is borrowed.
        let _ = self.on.subscribe().wait_for(|on| *on).await;
    }

    pub fn check(&self, purpose: NetPurpose, host: &str, hop: Hop) -> Result<(), SecurityError> {
        if self.is_enabled() {
            Err(SecurityError::AirGapEnabled)
        } else if purpose.allows(host, hop) {
            Ok(())
        } else {
            Err(SecurityError::HostNotAllowed)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::db::tests::temp_db;
    use std::time::Duration;

    #[test]
    fn check_matrix() {
        let (_dir, db) = temp_db();
        let guard = AirGapGuard::load(&db).unwrap();
        for on in [true, false] {
            guard.set_enabled(&db, on).unwrap();
            for p in NetPurpose::ALL {
                let others = NetPurpose::ALL.into_iter().filter(|o| *o != p);
                let denied = ["evil.example", &format!("x.{}", p.host())]
                    .map(String::from)
                    .into_iter()
                    .chain(others.map(|o| o.host().to_owned()));
                let allowed = guard.check(p, p.host(), Hop::First);
                if on {
                    assert!(
                        matches!(allowed, Err(SecurityError::AirGapEnabled)),
                        "{p:?}"
                    );
                } else {
                    assert!(allowed.is_ok(), "{p:?}");
                    assert!(guard.check(p, &p.host().to_uppercase(), Hop::First).is_ok());
                }
                for host in denied {
                    let r = guard.check(p, &host, Hop::First);
                    if on {
                        assert!(matches!(r, Err(SecurityError::AirGapEnabled)));
                    } else {
                        assert!(
                            matches!(r, Err(SecurityError::HostNotAllowed)),
                            "{p:?} {host}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn each_purpose_redirects_only_to_its_own_cdn_host() {
        let (_dir, db) = temp_db();
        let guard = AirGapGuard::load(&db).unwrap();
        let (md, up) = (NetPurpose::ModelDownload, NetPurpose::UpdateCheck);
        let (hf, gh) = ("us.aws.cdn.hf.co", RELEASE_ASSET_HOST);
        for (p, host) in [(md, hf), (up, gh)] {
            assert!(matches!(
                guard.check(p, host, Hop::Redirect),
                Err(SecurityError::AirGapEnabled)
            ));
        }
        guard.set_enabled(&db, false).unwrap();
        #[rustfmt::skip]
        let table = [
            (md, hf, Hop::Redirect, true),
            (md, "CDN-LFS.HF.CO", Hop::Redirect, true),
            (md, md.host(), Hop::Redirect, true),
            (md, hf, Hop::First, false),
            (md, "hf.co", Hop::Redirect, false),
            (md, "evil-hf.co", Hop::Redirect, false),
            (md, "hf.co.evil.example", Hop::Redirect, false),
            (md, gh, Hop::Redirect, false),
            (up, "github.com", Hop::First, true),
            (up, "github.com", Hop::Redirect, true),
            (up, gh, Hop::Redirect, true),
            (up, "Release-Assets.GitHubUserContent.com", Hop::Redirect, true),
            (up, gh, Hop::First, false),
            (up, hf, Hop::Redirect, false),
            (up, "objects.githubusercontent.com", Hop::Redirect, false),
            (up, "x.release-assets.githubusercontent.com", Hop::Redirect, false),
            (up, "release-assets.githubusercontent.com.evil.example", Hop::Redirect, false),
            (up, "api.github.com", Hop::Redirect, false),
        ];
        for (p, host, hop, allowed) in table {
            let r = guard.check(p, host, hop);
            if allowed {
                assert!(r.is_ok(), "{p:?} {host} {hop:?}");
            } else {
                assert!(
                    matches!(r, Err(SecurityError::HostNotAllowed)),
                    "{p:?} {host} {hop:?}"
                );
            }
        }
    }

    #[test]
    fn turning_on_waits_for_in_flight_requests() {
        let (_dir, db) = temp_db();
        let (guard, p) = (AirGapGuard::load(&db).unwrap(), NetPurpose::ModelDownload);
        guard.set_enabled(&db, false).unwrap();
        let req = guard.begin(p, p.host(), Hop::First).unwrap();
        let (g, d) = (&guard, &db);
        std::thread::scope(|s| {
            let (tx, rx) = std::sync::mpsc::channel();
            s.spawn(move || {
                g.set_enabled(d, true).unwrap();
                tx.send(()).unwrap();
            });
            // The in-flight request is told to stop...
            tauri::async_runtime::block_on(g.turned_on());
            // ...and ON is not acknowledged while it is still in flight.
            assert!(rx.recv_timeout(Duration::from_millis(200)).is_err());
            drop(req);
            rx.recv_timeout(Duration::from_secs(5)).unwrap();
        });
        assert!(matches!(
            guard.begin(p, p.host(), Hop::First),
            Err(SecurityError::AirGapEnabled)
        ));
        // A blocked request is not left in flight, so the next ON returns at once.
        guard.set_enabled(&db, false).unwrap();
        guard.set_enabled(&db, true).unwrap();
    }

    #[test]
    fn hosts_are_bare_and_distinct() {
        let hosts = NetPurpose::ALL.map(NetPurpose::host);
        for h in hosts {
            assert!(!h.is_empty() && !h.contains(['/', ':']), "{h}");
        }
        assert_ne!(hosts[0], hosts[1]);
    }

    #[test]
    fn default_on_and_persisted() {
        let (dir, db) = temp_db();
        assert!(AirGapGuard::load(&db).unwrap().is_enabled());
        AirGapGuard::load(&db)
            .unwrap()
            .set_enabled(&db, false)
            .unwrap();
        drop(db);
        let db = Db::open(
            &dir.path().join("test.db"),
            &crate::storage::keychain::DbKey::from_slice(&[1; 32]).unwrap(),
        )
        .unwrap();
        assert!(!AirGapGuard::load(&db).unwrap().is_enabled());
        db.set_setting(SETTING, "garbage").unwrap();
        assert!(AirGapGuard::load(&db).unwrap().is_enabled());
    }

    #[test]
    fn a_lift_is_never_saved_and_ends_with_the_last_one() {
        let (_dir, db) = temp_db();
        let guard = AirGapGuard::load(&db).unwrap();
        let first = guard.lift(&db);
        assert!(guard
            .check(NetPurpose::ModelDownload, "huggingface.co", Hop::First)
            .is_ok());
        // A crash now: the relaunch loads the saved row, which is still ON.
        assert!(AirGapGuard::load(&db).unwrap().is_enabled());
        // An overlapping lift keeps Air-Gap OFF after the first one ends.
        let second = guard.lift(&db);
        drop(first);
        assert!(!guard.is_enabled());
        drop(second);
        assert!(guard.is_enabled());

        // A toggle to OFF during the action wins over the saved ON.
        let lift = guard.lift(&db);
        guard.set_enabled(&db, false).unwrap();
        drop(lift);
        assert!(!guard.is_enabled());
        // Lifting while already OFF leaves it OFF.
        drop(guard.lift(&db));
        assert!(!guard.is_enabled());
    }
}
