export type QuickAction = "toggle_listening";

export type GrailQuickActionsModuleEvents = {
  onAction: (event: { action: QuickAction }) => void;
};
