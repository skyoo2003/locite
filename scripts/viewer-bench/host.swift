// SPDX-License-Identifier: GPL-3.0-or-later
// The window of run.mjs: host <url> <cap MB> <print every n pages>. A real WKWebView at the library's
// size. It prints the page's events with the memory of WebKit's content and GPU processes, and exits
// at the cap. The process ids and the occlusion switch are private WebKit API: bench only.
import AppKit
import WebKit

func footprint(_ pid: pid_t) -> Int {
	var info = rusage_info_v4()
	let failed = withUnsafeMutablePointer(to: &info) {
		$0.withMemoryRebound(to: rusage_info_t?.self, capacity: 1) {
			proc_pid_rusage(pid, RUSAGE_INFO_V4, $0)
		}
	}
	return failed == 0 ? Int(info.ri_phys_footprint / 1_048_576) : 0
}

final class Host: NSObject, WKScriptMessageHandler, WKNavigationDelegate {
	let cap = Int(CommandLine.arguments[2])!, every = Int(CommandLine.arguments[3])!
	var web: WKWebView!, window: NSWindow!, peak = 0, page = 0

	func memory() -> Int {
		let now = ["_webProcessIdentifier", "_gpuProcessIdentifier"]
			.map { footprint((web.value(forKey: $0) as? NSNumber)?.int32Value ?? 0) }
			.reduce(0, +)
		peak = max(peak, now)
		return now
	}
	func report(_ event: String) {
		print("\(event) page=\(page) mb=\(memory()) peak=\(peak)")
		fflush(stdout)
	}
	func start() {
		let config = WKWebViewConfiguration()
		config.websiteDataStore = .nonPersistent()
		config.userContentController.add(self, name: "bench")
		web = WKWebView(frame: NSRect(x: 0, y: 0, width: 1080, height: 720), configuration: config)
		web.navigationDelegate = self
		// A covered window stops its animation frames, and pdf.js draws in them.
		let occlusion = NSSelectorFromString("_setWindowOcclusionDetectionEnabled:")
		if web.responds(to: occlusion) {
			typealias Set = @convention(c) (AnyObject, Selector, Bool) -> Void
			unsafeBitCast(web.method(for: occlusion), to: Set.self)(web, occlusion, false)
		}
		window = NSWindow(
			contentRect: NSRect(x: 80, y: 80, width: 1080, height: 720), styleMask: [.titled],
			backing: .buffered, defer: false)
		window.contentView = web
		window.orderFrontRegardless()
		web.load(URLRequest(url: URL(string: CommandLine.arguments[1])!))
		Timer.scheduledTimer(withTimeInterval: 0.25, repeats: true) { _ in
			if self.memory() > self.cap {
				self.report("cap")
				exit(3)
			}
		}
	}
	func webViewWebContentProcessDidTerminate(_: WKWebView) {
		report("content process died")
		exit(4)
	}
	func userContentController(_: WKUserContentController, didReceive message: WKScriptMessage) {
		let text = message.body as! String
		let event = try! JSONSerialization.jsonObject(with: Data(text.utf8)) as! [String: Any]
		if let n = event["page"] as? Int {
			page = n
			if n % every != 0 { return }
		}
		report(text)
		if event["event"] as? String == "done" { exit(0) }
		if event["event"] as? String == "failed" { exit(1) }
	}
}

let app = NSApplication.shared
app.setActivationPolicy(.accessory)
let host = Host()
host.start()
app.run()
