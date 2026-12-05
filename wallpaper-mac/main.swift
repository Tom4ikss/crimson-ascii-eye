// CrimsonEye — live desktop wallpaper for macOS.
//
// Shows eye.html (the Crimson ASCII Eye engine on WebGL2, same as term-rs) in a
// borderless window at desktop level on every screen and every Space, under the
// desktop icons. The global cursor position is fed to the page as synthetic
// `mousemove` events, so the eye follows the mouse across the whole desktop.
// Clicks pass through to the desktop. Controlled from a menu bar icon.

import AppKit
import WebKit

private let fpsChoices = [15, 24, 30, 60]
/// Symbol cell sizes in points (width x height), like a terminal font size.
private let cellChoices: [(title: String, w: Int, h: Int)] = [
    ("Tiny", 4, 8), ("Small", 5, 10), ("Medium", 6, 12), ("Large", 7, 14), ("Huge", 8, 16),
]

/// Caps the page's requestAnimationFrame loop at `window.__eyeFps` frames per second.
/// Uses a timer between frames so the page does not wake up on every display refresh.
private func throttleScript(fps: Int) -> String {
    """
    (() => {
      window.__eyeFps = \(fps);
      const raf = window.requestAnimationFrame.bind(window);
      let last = 0;
      window.requestAnimationFrame = (cb) => {
        const wait = Math.max(0, last + 1000 / window.__eyeFps - performance.now() - 2);
        return setTimeout(() => raf((ts) => { last = ts; cb(ts); }), wait);
      };
    })();
    """
}

private func cellScript(w: Int, h: Int) -> String {
    "window.eyeSetCell && window.eyeSetCell(\(w), \(h));"
}

private final class EyeWindow: NSWindow {
    override var canBecomeKey: Bool { false }
    override var canBecomeMain: Bool { false }
}

private struct ScreenView {
    let window: NSWindow
    let web: WKWebView
    let frame: NSRect
}

@MainActor
final class Controller: NSObject, NSApplicationDelegate, WKNavigationDelegate {
    private var views: [ScreenView] = []
    private var statusItem: NSStatusItem!
    private var mouseTimer: Timer?
    private var lastMouse = NSPoint(x: CGFloat.nan, y: CGFloat.nan)
    private var paused = false
    private var asleep = false
    private let defaults = UserDefaults.standard

    private var fps: Int {
        get { let v = defaults.integer(forKey: "fps"); return fpsChoices.contains(v) ? v : 30 }
        set { defaults.set(newValue, forKey: "fps") }
    }

    /// Index into `cellChoices`; Medium (6x12 pt) by default.
    private var cell: Int {
        get {
            let v = defaults.object(forKey: "cell") as? Int ?? 2
            return cellChoices.indices.contains(v) ? v : 2
        }
        set { defaults.set(newValue, forKey: "cell") }
    }

    private var currentCellScript: String {
        let c = cellChoices[cell]
        return cellScript(w: c.w, h: c.h)
    }

    func applicationDidFinishLaunching(_ notification: Notification) {
        buildStatusItem()
        buildWindows()
        startMouseTimer()

        NotificationCenter.default.addObserver(
            self, selector: #selector(screensChanged),
            name: NSApplication.didChangeScreenParametersNotification, object: nil)
        let ws = NSWorkspace.shared.notificationCenter
        ws.addObserver(self, selector: #selector(goToSleep), name: NSWorkspace.screensDidSleepNotification, object: nil)
        ws.addObserver(self, selector: #selector(wakeUp), name: NSWorkspace.screensDidWakeNotification, object: nil)
        let dnc = DistributedNotificationCenter.default()
        dnc.addObserver(self, selector: #selector(goToSleep), name: .init("com.apple.screenIsLocked"), object: nil)
        dnc.addObserver(self, selector: #selector(wakeUp), name: .init("com.apple.screenIsUnlocked"), object: nil)
    }

    // MARK: windows

    private func buildWindows() {
        guard let page = Bundle.main.url(forResource: "eye", withExtension: "html") else {
            NSLog("CrimsonEye: eye.html not found in the app bundle")
            NSApp.terminate(nil)
            return
        }
        // Dock draws the wallpaper at desktop-1 and per-Space helper windows at desktop+1;
        // Finder icons live at desktop+20. +2 is above all Dock layers and below the icons.
        let level = NSWindow.Level(rawValue: Int(CGWindowLevelForKey(.desktopWindow)) + 2)

        for screen in NSScreen.screens {
            let frame = screen.frame
            let window = EyeWindow(contentRect: frame, styleMask: .borderless, backing: .buffered, defer: false)
            window.setFrame(frame, display: false)
            window.level = level
            window.collectionBehavior = [.canJoinAllSpaces, .stationary, .ignoresCycle, .fullScreenNone]
            window.ignoresMouseEvents = true
            window.isOpaque = true
            window.hasShadow = false
            window.backgroundColor = NSColor(srgbRed: 3 / 255, green: 3 / 255, blue: 4 / 255, alpha: 1)
            window.isReleasedWhenClosed = false

            let config = WKWebViewConfiguration()
            config.userContentController.addUserScript(
                WKUserScript(source: throttleScript(fps: fps), injectionTime: .atDocumentStart, forMainFrameOnly: true))
            let web = WKWebView(frame: NSRect(origin: .zero, size: frame.size), configuration: config)
            web.autoresizingMask = [.width, .height]
            web.navigationDelegate = self
            window.contentView = web
            web.loadFileURL(page, allowingReadAccessTo: page.deletingLastPathComponent())

            if !paused && !asleep { window.orderFront(nil) }
            views.append(ScreenView(window: window, web: web, frame: frame))
        }
        lastMouse = NSPoint(x: CGFloat.nan, y: CGFloat.nan)
    }

    private func tearDownWindows() {
        for v in views {
            v.web.navigationDelegate = nil
            v.window.orderOut(nil)
            v.window.close()
        }
        views.removeAll()
    }

    func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) {
        webView.evaluateJavaScript(currentCellScript) { _, error in
            if let error { NSLog("CrimsonEye: cell size script failed: \(error)") }
        }
    }

    @objc private func screensChanged() {
        tearDownWindows()
        buildWindows()
    }

    // MARK: cursor

    private func startMouseTimer() {
        mouseTimer?.invalidate()
        let timer = Timer(timeInterval: 1.0 / 60.0, target: self, selector: #selector(pollMouse), userInfo: nil, repeats: true)
        RunLoop.main.add(timer, forMode: .common)
        mouseTimer = timer
    }

    private func stopMouseTimer() {
        mouseTimer?.invalidate()
        mouseTimer = nil
    }

    @objc private func pollMouse() {
        let p = NSEvent.mouseLocation // global, bottom-left origin
        if p == lastMouse { return }
        lastMouse = p
        for v in views where v.window.occlusionState.contains(.visible) {
            // page coordinates: top-left origin of this screen; points == CSS px.
            // Outside this screen the page clamps the target, so the eye looks toward the cursor's screen.
            let x = p.x - v.frame.minX
            let y = v.frame.maxY - p.y
            v.web.evaluateJavaScript(
                "window.dispatchEvent(new MouseEvent('mousemove', {clientX: \(x), clientY: \(y)}))",
                completionHandler: nil)
        }
    }

    // MARK: pause / sleep

    private func applyVisibility() {
        let show = !paused && !asleep
        for v in views {
            if show { v.window.orderFront(nil) } else { v.window.orderOut(nil) }
        }
        if show { startMouseTimer() } else { stopMouseTimer() }
    }

    @objc private func goToSleep() {
        asleep = true
        applyVisibility()
    }

    @objc private func wakeUp() {
        asleep = false
        applyVisibility()
    }

    // MARK: menu bar

    private func buildStatusItem() {
        statusItem = NSStatusBar.system.statusItem(withLength: NSStatusItem.squareLength)
        statusItem.button?.image = NSImage(systemSymbolName: "eye", accessibilityDescription: "Crimson Eye")
        rebuildMenu()
    }

    private func rebuildMenu() {
        let menu = NSMenu()
        let title = NSMenuItem(title: "Crimson Eye", action: nil, keyEquivalent: "")
        title.isEnabled = false
        menu.addItem(title)
        menu.addItem(.separator())

        let fpsMenu = NSMenu()
        for f in fpsChoices {
            let item = NSMenuItem(title: "\(f) FPS", action: #selector(setFps(_:)), keyEquivalent: "")
            item.target = self
            item.tag = f
            item.state = f == fps ? .on : .off
            fpsMenu.addItem(item)
        }
        let fpsItem = NSMenuItem(title: "Frame rate", action: nil, keyEquivalent: "")
        fpsItem.submenu = fpsMenu
        menu.addItem(fpsItem)

        let cellMenu = NSMenu()
        for (i, c) in cellChoices.enumerated() {
            let item = NSMenuItem(title: "\(c.title) — \(c.w)×\(c.h) pt", action: #selector(setCell(_:)), keyEquivalent: "")
            item.target = self
            item.tag = i
            item.state = i == cell ? .on : .off
            cellMenu.addItem(item)
        }
        let cellItem = NSMenuItem(title: "Symbol size", action: nil, keyEquivalent: "")
        cellItem.submenu = cellMenu
        menu.addItem(cellItem)

        let pauseItem = NSMenuItem(title: paused ? "Resume" : "Pause", action: #selector(togglePause), keyEquivalent: "p")
        pauseItem.target = self
        menu.addItem(pauseItem)

        menu.addItem(.separator())
        let quit = NSMenuItem(title: "Quit", action: #selector(NSApplication.terminate(_:)), keyEquivalent: "q")
        menu.addItem(quit)
        statusItem.menu = menu
    }

    @objc private func setFps(_ sender: NSMenuItem) {
        fps = sender.tag
        for v in views { v.web.evaluateJavaScript("window.__eyeFps = \(fps)", completionHandler: nil) }
        // new pages (e.g. after a screen change) pick it up from the user script
        for v in views {
            v.web.configuration.userContentController.removeAllUserScripts()
            v.web.configuration.userContentController.addUserScript(
                WKUserScript(source: throttleScript(fps: fps), injectionTime: .atDocumentStart, forMainFrameOnly: true))
        }
        rebuildMenu()
    }

    @objc private func setCell(_ sender: NSMenuItem) {
        cell = sender.tag
        for v in views { v.web.evaluateJavaScript(currentCellScript, completionHandler: nil) }
        rebuildMenu()
    }

    @objc private func togglePause() {
        paused.toggle()
        applyVisibility()
        rebuildMenu()
    }
}

MainActor.assumeIsolated {
    let app = NSApplication.shared
    let controller = Controller()
    app.delegate = controller
    app.setActivationPolicy(.accessory)
    app.run()
}
