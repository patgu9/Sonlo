import Foundation

public struct TranscriptState: Equatable, Sendable {
    public var turnGen: UInt64
    public var inputText: String
    public var outputText: String
    public var inputLanguageCode: String?
    public var outputLanguageCode: String?
    public var isInputFinished: Bool
    public var isOutputFinished: Bool

    public init(
        turnGen: UInt64 = 0,
        inputText: String = "",
        outputText: String = "",
        inputLanguageCode: String? = nil,
        outputLanguageCode: String? = nil,
        isInputFinished: Bool = false,
        isOutputFinished: Bool = false
    ) {
        self.turnGen = turnGen
        self.inputText = inputText
        self.outputText = outputText
        self.inputLanguageCode = inputLanguageCode
        self.outputLanguageCode = outputLanguageCode
        self.isInputFinished = isInputFinished
        self.isOutputFinished = isOutputFinished
    }

    public var hasContent: Bool {
        !inputText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            || !outputText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }
}
