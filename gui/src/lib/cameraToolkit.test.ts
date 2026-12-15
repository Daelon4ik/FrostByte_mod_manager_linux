import { describe, expect, test } from "vitest";
import { hotkeys, keyName, readSettings, speeds, toggles, writeSettings } from "./cameraToolkit";

const ini = [
  "[GENERAL]",
  ...Object.keys(toggles).map((key) => `${key} = 1`),
  "DefaultNodeTime = 5.0f",
  "[CAMERA_SETTINGS]",
  ...Object.keys(speeds).filter((key) => key !== "DefaultNodeTime").map((key) => `${key}=10.0`),
  "[HOTKEYS]",
  ...Object.keys(hotkeys).map((key) => `${key} = 0 // free`),
  "[CUSTOM]",
  "ToggleUI = 23",
].join("\r\n");

describe("Camera Toolkit", () => {
  test("preserves comments, line endings, the float suffix and unrelated settings", () => {
    const values = readSettings(ini);
    expect(Object.keys(values)).toHaveLength(32);
    expect(writeSettings(ini, values)).toBe(ini);
    values.ToggleUI = 112;
    values.MoveSpeed = 2.5;
    values.DefaultNodeTime = 3;
    values.OpenUIOnStartup = 0;
    const updated = writeSettings(ini, values);
    expect(updated).toContain("ToggleUI = 112 // free\r\n");
    expect(updated).toContain("DefaultNodeTime = 3.0f\r\n");
    expect(updated).toContain("MoveSpeed=2.5\r\n");
    expect(updated.endsWith("ToggleUI = 23")).toBe(true);
    expect(readSettings(updated)).toEqual(values);
  });

  test("rejects incomplete or invalid settings before saving", () => {
    expect(() => readSettings("[GENERAL]")).toThrow();
    for (const [key, value] of Object.entries({ MoveSpeed: NaN, ToggleUI: 256, ToggleHUD: -1, UseMouseToRotate: 2 })) {
      expect(() => writeSettings(ini, { ...readSettings(ini), [key]: value })).toThrow();
    }
  });

  test("displays the default camera controls and unbound keys", () => {
    expect([112, 113, 20, 116, 73, 49, 189, 187, 0].map(keyName))
      .toEqual(["F1", "F2", "Caps Lock", "F5", "I", "1", "−", "=", "Нет"]);
  });
});
