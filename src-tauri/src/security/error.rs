// SPDX-License-Identifier: GPL-3.0-or-later
/// Messages never carry paths or hosts.
#[derive(Debug, thiserror::Error)]
pub enum SecurityError {
    #[error("network is disabled by Air-Gap mode")]
    AirGapEnabled,
    #[error("host is not allowed for this purpose")]
    HostNotAllowed,
    #[error("path is outside the registered folder")]
    OutsideScope,
    #[error("path could not be resolved")]
    Unresolvable(#[source] std::io::Error),
    #[error("sensitive-detail patterns did not compile")]
    PiiPatterns,
}
