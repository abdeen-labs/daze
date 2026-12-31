#if os(macOS)
    import AppKit
    import DazeFFI
    import Foundation
    import Testing

    @testable import Daze

    @MainActor
    struct AssistantsTests {
        @MainActor private struct Page {
            let temporary: TemporaryEngine
            let commands: SettingsCommands
            let model: AssistantsModel

            init() throws {
                temporary = try TemporaryEngine()
                commands = SettingsCommands(engine: temporary.client)
                model = AssistantsModel(commands: commands)
            }

            /// Enables assistants on an unused port to avoid conflicting with a running Daze instance.
            func listen() async throws -> UInt16 {
                for _ in 0..<20 {
                    await model.setPort(.random(in: 20_000...45_000))
                    await model.setEnabled(true)
                    if model.state?.status == .on { return try #require(model.state?.port) }
                }
                throw DazeError.Internal(message: "no free port")
            }
        }

        /// Creates a minimal app bundle containing only the `daze-mcp` helper.
        private static func makeApp(in folder: URL = .temporaryDirectory) throws -> URL {
            let app = folder.appending(path: "\(UUID().uuidString)/Da ze.app")
            let helpers = app.appending(path: "Contents/Helpers")
            try FileManager.default.createDirectory(
                at: helpers, withIntermediateDirectories: true)
            let made = FileManager.default.createFile(
                atPath: helpers.appending(path: "daze-mcp").path(percentEncoded: false),
                contents: Data(), attributes: [.posixPermissions: 0o755])
            try #require(made)
            return app
        }

        @Test func aPortInUseIsReportedAndAnotherOneHelps() async throws {
            let (first, second) = (try Page(), try Page())
            let port = try await first.listen()
            await second.model.setPort(port)
            await second.model.setEnabled(true)
            #expect(second.model.isEnabled.value)
            #expect(second.model.state?.status == .portTaken)

            await first.model.setEnabled(false)
            #expect(first.model.state?.status == .off)
            await second.model.tryAgain()
            #expect(second.model.state?.status == .on)
            #expect(second.commands.notice == nil)
        }

        @Test func anAddedAssistantCanBeChangedAndRemoved() async throws {
            let page = try Page()
            let app = try Self.makeApp()
            defer { try? FileManager.default.removeItem(at: app.deletingLastPathComponent()) }
            await page.model.setPort(23_456)
            let adding = AddAssistantModel(engine: page.temporary.client, app: app)
            adding.name = "  My helper "
            await adding.add()

            let setup = try #require(adding.setup)
            let file = try #require(
                try JSONSerialization.jsonObject(with: Data(setup.configFile.utf8))
                    as? [String: [String: [String: Any]]])
            let server = try #require(file["mcpServers"]?["daze"])
            #expect(
                server["command"] as? String
                    == app.appending(path: "Contents/Helpers/daze-mcp").path(percentEncoded: false))
            #expect((server["env"] as? [String: String])?["DAZE_MCP_PORT"] == "23456")

            await page.model.load()
            let added = try #require(page.model.state?.assistants.first)
            #expect(added.name == "My helper")
            #expect(added.access == .view)
            await page.model.setAccess(.edit, of: added.id)
            #expect(page.model.state?.assistants.first?.access == .edit)
            await page.model.remove(added.id)
            #expect(page.model.state?.assistants.isEmpty == true)
            await page.model.remove(added.id)
            #expect(page.commands.notice?.message.contains("assistant") == true)
        }

        @Test func aCalendarCanBeHiddenAndShownAgain() async throws {
            let page = try Page()
            let calendar = try page.temporary.engine.createLocalCalendar(
                name: "Private", color: "#D50000")
            await page.model.setHidden(true, calendar: calendar.id)
            #expect(page.model.state?.hiddenCalendarIds == [calendar.id])
            await page.model.setHidden(false, calendar: calendar.id)
            #expect(page.model.state?.hiddenCalendarIds == [])
        }

        @Test func onlyAChosenReminderListIsShared() async throws {
            let page = try Page()
            let lists = [FakeReminderList("home", "Home"), FakeReminderList("work", "Work")]
            page.temporary.engine.setSystemReminders(
                store: SystemReminderBridge(store: FakeReminderStore(lists: lists)))
            await page.model.load()
            #expect(page.model.state?.sharedReminderListIds == [])
            await page.model.setShared(true, reminderList: "home")
            #expect(page.model.state?.sharedReminderListIds == ["home"])
            #expect(await page.model.setShared(true, reminderList: "gone") == false)
            #expect(page.model.state?.sharedReminderListIds == ["home"])
            await page.model.setShared(false, reminderList: "home")
            #expect(page.model.state?.sharedReminderListIds == [])
        }

        @Test func theNameFollowsTheAppUntilItIsTyped() throws {
            let adding = AddAssistantModel(engine: try TemporaryEngine().client)
            adding.kind = .claudeCode
            #expect(adding.name == "Claude Code")
            adding.name = "Work laptop"
            adding.kind = .claudeDesktop
            #expect(adding.name == "Work laptop")
        }

        /// Translocated or missing app bundles would produce invalid setup paths.
        @Test func aCopyOfTheAppThatCannotServeAddsNothing() async throws {
            let folder = URL.temporaryDirectory.appending(path: "AppTranslocation")
            let moved = try Self.makeApp(in: folder)
            defer { try? FileManager.default.removeItem(at: folder) }
            let temporary = try TemporaryEngine()
            let empty = URL.temporaryDirectory.appending(path: "No such Daze.app")
            for (app, obstacle) in [
                (moved, AddAssistantModel.Obstacle.temporaryPlace), (empty, .noHelper),
            ] {
                let adding = AddAssistantModel(engine: temporary.client, app: app)
                #expect(adding.obstacle == obstacle)
                await adding.add()
                #expect(adding.setup == nil)
            }
            #expect(try temporary.engine.assistants().assistants.isEmpty)
        }

        @Test func theBuiltAppHoldsTheHelper() throws {
            #expect(AddAssistantModel(engine: try TemporaryEngine().client).obstacle == nil)
        }

        @Test(arguments: [
            ("47653", 47653), (" 1024 ", 1024), ("65535", 65535), ("1023", nil), ("65536", nil),
            ("", nil), ("80a", nil),
        ] as [(String, UInt16?)])
        func portsAreReadAsTyped(text: String, port: UInt16?) {
            #expect(AssistantsModel.port(from: text) == port)
        }

        @Test func copiedTextIsMarkedAsSecret() {
            let pasteboard = NSPasteboard.withUniqueName()
            defer { pasteboard.releaseGlobally() }
            pasteboard.copySecret("daze_key")
            #expect(pasteboard.string(forType: .string) == "daze_key")
            #expect(
                pasteboard.types?.contains(.init("org.nspasteboard.ConcealedType")) == true)
        }
    }
#endif
