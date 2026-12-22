import SwiftUI

@main
struct GrailWatchApp: App {
  @StateObject private var recorder = RecordingController()
  @StateObject private var syncController = WatchSyncController()

  var body: some Scene {
    WindowGroup {
      ContentView(
        recorder: recorder,
        syncController: syncController
      )
    }
  }
}
