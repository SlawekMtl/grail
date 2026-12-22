import { NativeModule, requireOptionalNativeModule } from "expo";

import type {
  GrailQuickActionsModuleEvents,
  QuickAction,
} from "./GrailQuickActions.types";

declare class GrailQuickActionsModule extends NativeModule<GrailQuickActionsModuleEvents> {
  consumePendingAction(): QuickAction | null;
}

export default requireOptionalNativeModule<GrailQuickActionsModule>(
  "GrailQuickActions",
);
