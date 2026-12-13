import AppKit
import SonloMacCore

@main
struct SonloAppMain {
    @MainActor
    static func main() {
        let app = NSApplication.shared
        app.setActivationPolicy(.accessory)

        let model = AppModel()
        let coordinator = AppCoordinator(model: model)
        app.delegate = coordinator
        withExtendedLifetime(coordinator) {
            app.run()
        }
    }
}
