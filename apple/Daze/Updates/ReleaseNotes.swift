#if os(macOS)
    import SwiftUI

    /// Parsed release notes supporting headings, bullet items, and paragraphs from `CHANGELOG.md`.
    nonisolated struct ReleaseNotes: Equatable, Sendable {
        enum Kind: Sendable { case heading, item, paragraph }

        struct Block: Equatable, Sendable {
            let kind: Kind
            let text: AttributedString
        }

        let blocks: [Block]

        init(markdown: String) {
            var blocks: [(kind: Kind, text: String)] = []
            // Whether the next plain line continues the previous block.
            var isOpen = false
            for line in markdown.split(separator: /\r?\n/, omittingEmptySubsequences: false) {
                let line = line.trimmingCharacters(in: .whitespaces)
                if line.isEmpty {
                    isOpen = false
                } else if let heading = line.wholeMatch(of: /#{1,6}\s+(.+)/) {
                    blocks.append((.heading, String(heading.1)))
                    isOpen = false
                } else if let item = line.wholeMatch(of: /[-*+]\s+(.+)/) {
                    blocks.append((.item, String(item.1)))
                    isOpen = true
                } else if isOpen {
                    blocks[blocks.count - 1].text += " " + line
                } else {
                    blocks.append((.paragraph, line))
                    isOpen = true
                }
            }
            self.blocks = blocks.map { Block(kind: $0.kind, text: Self.inline($0.text)) }
        }

        /// Parses inline Markdown (bold, italics, code, links), falling back to plain text on
        /// invalid syntax.
        private static func inline(_ markdown: String) -> AttributedString {
            let options = AttributedString.MarkdownParsingOptions(
                interpretedSyntax: .inlineOnlyPreservingWhitespace)
            return (try? AttributedString(markdown: markdown, options: options))
                ?? AttributedString(markdown)
        }
    }

    struct ReleaseNotesView: View {
        let notes: ReleaseNotes

        var body: some View {
            VStack(alignment: .leading, spacing: Theme.Space.m) {
                ForEach(notes.blocks.enumerated(), id: \.offset) { index, block in
                    switch block.kind {
                    case .heading:
                        Text(block.text)
                            .font(Theme.Typeface.section)
                            .padding(.top, index == 0 ? 0 : Theme.Space.m)
                            .accessibilityAddTraits(.isHeader)
                    case .item:
                        HStack(alignment: .firstTextBaseline, spacing: Theme.Space.m) {
                            Text(verbatim: "•")
                                .foregroundStyle(.dazeAccent)
                                .accessibilityHidden(true)
                            Text(block.text)
                        }
                    case .paragraph:
                        Text(block.text)
                    }
                }
            }
            .fixedSize(horizontal: false, vertical: true)
            .frame(maxWidth: .infinity, alignment: .leading)
            .textSelection(.enabled)
        }
    }
#endif
