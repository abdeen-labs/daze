import SwiftUI

/// A card's title with its actions beside the first line, or above it at accessibility text
/// sizes, where words need the full width.
struct TitleWithActions<Title: View, Actions: View>: View {
    #if os(iOS)
        @Environment(\.dynamicTypeSize) private var typeSize
    #endif

    @ViewBuilder let title: Title
    @ViewBuilder let actions: Actions

    var body: some View {
        #if os(iOS)
            if typeSize.isAccessibilitySize {
                VStack(alignment: .leading, spacing: Theme.Space.m) {
                    HStack(spacing: 0) {
                        Spacer(minLength: 0)
                        actions
                    }
                    title
                }
            } else {
                line
            }
        #else
            line
        #endif
    }

    private var line: some View {
        HStack(alignment: .top, spacing: Theme.Space.s) {
            title
            Spacer(minLength: 0)
            actions
        }
    }
}

/// Edit and delete actions for an event or reminder, aligned with a title in `font`. On iPhone,
/// Edit is a button of its own; on the Mac both are in the "…" menu.
struct CardActions<Style: ButtonStyle>: View {
    @ScaledMetric(relativeTo: .body) private var icon: CGFloat = 18

    /// Names the menu for VoiceOver.
    let options: LocalizedStringKey
    let font: Font
    let style: Style
    let edit: () -> Void
    let delete: () -> Void

    var body: some View {
        #if os(iOS)
            // `BesideTitle` reserves only an icon's width, so the gap keeps the buttons apart.
            HStack(spacing: max(Theme.Control.height - icon, Theme.Space.m)) {
                BesideTitle(font: font) {
                    Button("Edit", icon: .pencil, action: edit).buttonStyle(style)
                }
                menu
            }
        #else
            menu
        #endif
    }

    private var menu: some View {
        BesideTitle(font: font) {
            ActionMenu(style: style) {
                Label(options, icon: .more)
            } rows: {
                #if os(macOS)
                    CommandButton("Edit", icon: .pencil, action: edit)
                #endif
                CommandButton("Delete", icon: .trash, role: .destructive, action: delete)
            }
        }
    }
}
