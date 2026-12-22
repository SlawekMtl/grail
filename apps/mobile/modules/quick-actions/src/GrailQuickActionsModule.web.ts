import { NativeModule, registerWebModule } from "expo";

import type {
  GrailQuickActionsModuleEvents,
  QuickAction,
} from "./GrailQuickActions.types";

class GrailQuickActionsModule extends NativeModule<GrailQuickActionsModuleEvents> {
  consumePendingAction(): QuickAction | null {
    return null;
  }
}

export default registerWebModule(
  GrailQuickActionsModule,
  "GrailQuickActions",
);
