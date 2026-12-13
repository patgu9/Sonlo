import AppKit
import SonloMacCore

@main
struct SonloAppMain {
    @MainActor
    private static var retainedCoordinator: AppCoordinator?

    @MainActor
    static func main() {
        let app = NSApplication.shared
        app.setActivationPolicy(.accessory)

        let model = AppModel()
        let coordinator = AppCoordinator(model: model)
        retainedCoordinator = coordinator
        app.delegate = coordinator
        withExtendedLifetime(coordinator) {
            app.run()
        }
        retainedCoordinator = nil
    }
}
