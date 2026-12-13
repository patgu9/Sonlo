import SwiftUI

struct LanguagePickerSheetView: View {
    @Environment(\.dismiss) private var dismiss
    let model: AppModel
    @State private var searchQuery = ""

    private var trimmedQuery: String {
        searchQuery.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    private var filteredLanguages: [SupportedLanguage] {
        guard !trimmedQuery.isEmpty else { return LanguageCatalog.all }
        return LanguageCatalog.all.filter { lang in
            lang.code.localizedCaseInsensitiveContains(trimmedQuery)
                || lang.englishName.localizedCaseInsensitiveContains(trimmedQuery)
                || (lang.chineseName?.localizedCaseInsensitiveContains(trimmedQuery) ?? false)
        }
    }

    var body: some View {
        NavigationStack {
            List {
                ForEach(filteredLanguages) { language in
                    Button {
                        selectLanguage(language)
                    } label: {
                        HStack {
                            VStack(alignment: .leading, spacing: 2) {
                                Text(language.chineseName ?? language.englishName)
                                    .foregroundStyle(.primary)
                                Text(language.detailSubtitle)
                                    .font(.footnote.monospaced())
                                    .foregroundStyle(.secondary)
                            }
                            Spacer()
                            if language.code == model.targetLanguage {
                                Image(systemName: "checkmark")
                                    .foregroundStyle(Color.accentColor)
                                    .accessibilityLabel("当前已选")
                            }
                        }
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                }
            }
            .overlay {
                if filteredLanguages.isEmpty {
                    ContentUnavailableView.search(text: trimmedQuery)
                }
            }
            .navigationTitle("选择目标语言")
            .searchable(
                text: $searchQuery,
                prompt: "搜索语言名称或代码（如 日语、ja、English）"
            )
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("关闭", action: closeSheet)
                }
            }
        }
        .frame(minWidth: 420, idealWidth: 460, minHeight: 420, idealHeight: 480)
    }

    private func selectLanguage(_ language: SupportedLanguage) {
        model.setTargetLanguage(language.code)
        dismiss()
    }

    private func closeSheet() {
        dismiss()
    }
}
