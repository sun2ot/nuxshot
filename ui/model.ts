/** Pure UI state and host boundary types.
 *
 * Keeping these functions free of NSH signals makes settings behavior
 * executable in a headless TypeScript check and keeps rendering declarative.
 */

export type Preferences = {
  directory: string;
  notifications: boolean;
  sounds: boolean;
  auto_save: boolean;
  tray_capture: boolean;
  delay: number;
  magnifier: boolean;
  snap: boolean;
  decoration: boolean;
  cursor: boolean;
  ink: number;
  weight: number;
  opacity: number;
  zoom: number;
  language: string;
  ocr_backend: "system" | "rapidocr";
  ocr_model: string;
  scroll_pause: number;
  scroll_interval: number;
};

export type Settings = { preferences: Preferences; shortcuts: string[] };
export type SaveResult = { settings: Settings; warning: string };
export type LaunchCommand =
  "capture" | "delay" | "window" | "full" | "pin" | "pictures" | "kde";

export function updatePreference<K extends keyof Preferences>(
  settings: Settings,
  key: K,
  value: Preferences[K],
): Settings {
  return {
    ...settings,
    preferences: { ...settings.preferences, [key]: value },
  };
}

export function acceptsSaveResult(
  submittedRevision: number,
  currentRevision: number,
): boolean {
  return submittedRevision === currentRevision;
}

export function errorText(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}
