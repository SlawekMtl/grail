import { requireNativeView } from "expo";
import type { ViewProps } from "react-native";

export const GrailShortcutsButton = requireNativeView<ViewProps>(
  "GrailQuickActions",
);
