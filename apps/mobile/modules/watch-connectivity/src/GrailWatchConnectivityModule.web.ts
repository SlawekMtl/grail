import { NativeModule, registerWebModule } from "expo";

import type {
  GrailWatchConnectivityModuleEvents,
  PendingWatchRecording,
  WatchConnectivityState,
} from "./GrailWatchConnectivity.types";

class GrailWatchConnectivityModule extends NativeModule<GrailWatchConnectivityModuleEvents> {
  updateAccount(_userId: string | null, _email: string | null): void {}

  getState(): WatchConnectivityState {
    return {
      supported: false,
      activationState: "unsupported",
      paired: false,
      watchAppInstalled: false,
      reachable: false,
    };
  }

  getPendingRecordings(): PendingWatchRecording[] {
    return [];
  }

  markRecordingImported(_id: string): void {}
}

export default registerWebModule(
  GrailWatchConnectivityModule,
  "GrailWatchConnectivityModule",
);
