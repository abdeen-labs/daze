import SwiftUI

/// Lays out a card title beside its action buttons, stacking actions above the title at
/// accessibility text sizes.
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

/// Edit and delete controls for an event or reminder card, baseline-aligned with `font`. On iOS,
/// Edit is a standalone button; on macOS, both actions live in the overflow menu.
struct CardActions<Style: ButtonStyle>: View {
    @ScaledMetric(relativeTo: .body) private var icon: CGFloat = 18

    /// Accessibility label for the overflow menu.
    let options: LocalizedStringKey
    let font: Font
    let style: Style
    let edit: () -> Void
    let delete: () -> Void

    var body: some View {
        #if os(iOS)
            // `BesideTitle` sizes to the icon width, so add spacing for touch-target separation.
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
