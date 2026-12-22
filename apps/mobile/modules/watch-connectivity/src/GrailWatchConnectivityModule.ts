import { NativeModule, requireOptionalNativeModule } from "expo";

import type {
  GrailWatchConnectivityModuleEvents,
  PendingWatchRecording,
  WatchConnectivityState,
} from "./GrailWatchConnectivity.types";

declare class GrailWatchConnectivityModule extends NativeModule<GrailWatchConnectivityModuleEvents> {
  updateAccount(userId: string | null, email: string | null): void;
  getState(): WatchConnectivityState;
  getPendingRecordings(): PendingWatchRecording[];
  markRecordingImported(id: string): void;
}

export default requireOptionalNativeModule<GrailWatchConnectivityModule>(
  "GrailWatchConnectivity",
);
