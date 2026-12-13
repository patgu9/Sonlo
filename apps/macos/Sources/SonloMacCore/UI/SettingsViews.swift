import SwiftUI

public struct SettingsRootView: View {
    @ObservedObject private var model: AppModel

    public init(model: AppModel) {
        self.model = model
    }

    public var body: some View {
        EmptyView()
    }
}

public struct FloatingHUDView: View {
    @ObservedObject private var model: AppModel

    public init(model: AppModel) {
        self.model = model
    }

    public var body: some View {
        EmptyView()
    }
}
