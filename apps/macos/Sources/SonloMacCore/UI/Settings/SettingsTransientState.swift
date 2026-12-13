import Foundation
import Observation

@MainActor
@Observable
public final class SettingsTransientState: CustomDebugStringConvertible {
    public var draftAPIKey: String = ""

    var canSaveDraft: Bool {
        !draftAPIKey.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }

    var saveError: String?

    public init() {}

    public func clearSensitiveDraft() {
        draftAPIKey = ""
        saveError = nil
    }

    public nonisolated var debugDescription: String {
        "SettingsTransientState(draftAPIKey: <redacted>)"
    }
}
