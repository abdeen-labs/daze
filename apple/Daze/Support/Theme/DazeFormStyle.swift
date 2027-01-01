import SwiftUI

/// Borderless settings form style with section headings and 1pt row dividers.
struct DazeFormStyle: FormStyle {
    func makeBody(configuration: Configuration) -> some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 28) {
                ForEach(sections: configuration.content) { FormSection(section: $0) }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.horizontal, Self.margin)
            .padding(.bottom, Theme.Space.xxl)
        }
        .scrollBounceBehavior(.basedOnSize)
        .fadesScrollEdges()
        .toggleStyle(.dazeSwitch)
        .labeledContentStyle(FormLineStyle())
    }

    #if os(macOS)
        static let margin: CGFloat = 28
    #else
        static let margin: CGFloat = 20
    #endif
}

private struct FormSection: View {
    let section: SectionConfiguration

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            if !section.header.isEmpty {
                section.header
                    .font(Theme.Typeface.section)
                    .foregroundStyle(.dazeInk)
                    .textCase(nil)
                    .padding(.bottom, Theme.Space.xs)
                    .accessibilityAddTraits(.isHeader)
            }
            ForEach(section.content) { row in
                if row.id != section.content.first?.id {
                    Rectangle().fill(.dazeLine).frame(height: 1).accessibilityHidden(true)
                }
                row
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.vertical, Theme.Space.m)
                    .frame(minHeight: 48)
            }
            if !section.footer.isEmpty {
                section.footer
                    .font(Theme.Typeface.note)
                    .foregroundStyle(.dazeMuted)
                    .fixedSize(horizontal: false, vertical: true)
                    .padding(.top, Theme.Space.xs)
            }
        }
    }
}

/// Places the control trailing on one line, falling back to stacked layout when width is tight.
private struct FormLineStyle: LabeledContentStyle {
    func makeBody(configuration: Configuration) -> some View {
        ViewThatFits(in: .horizontal) {
            HStack(spacing: Theme.Space.l) {
                VStack(alignment: .leading, spacing: 1) { configuration.label }
                Spacer(minLength: Theme.Space.l)
                configuration.content.foregroundStyle(.dazeMuted)
            }
            VStack(alignment: .leading, spacing: Theme.Space.m) {
                VStack(alignment: .leading, spacing: 1) { configuration.label }
                configuration.content.foregroundStyle(.dazeMuted)
            }
        }
    }
}

extension FormStyle where Self == DazeFormStyle {
    static var daze: DazeFormStyle { .init() }
}
