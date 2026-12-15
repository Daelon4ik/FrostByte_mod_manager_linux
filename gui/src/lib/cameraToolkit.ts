export const toggles = {
  OpenUIOnStartup: "Открывать меню при запуске",
  CreateNewTrackOnStartup: "Создавать новую траекторию",
  ResetCameraOnEnable: "Сбрасывать камеру при включении",
  UseMouseToRotate: "Вращать камеру мышью",
};

export const speeds = {
  DefaultNodeTime: "Время на точку, с",
  MoveSpeed: "Перемещение",
  RotationSpeed: "Вращение",
  RollSpeed: "Крен",
  FovSpeed: "Изменение угла обзора",
};

export const hotkeys = {
  ToggleUI: "Меню Camera Toolkit",
  ToggleCamera: "Свободная камера",
  ToggleHUD: "Интерфейс игры",
  PauseGame: "Пауза",
  ExitTool: "Выгрузить инструмент",
  ToggleMouseInput: "Ввод мышью",
  AddCameraNode: "Добавить точку",
  PlayTrack: "Воспроизвести траекторию",
  StopTrack: "Остановить воспроизведение",
  MoveCameraUp: "Вверх",
  MoveCameraDown: "Вниз",
  MoveCameraLeft: "Влево",
  MoveCameraRight: "Вправо",
  MoveCameraForward: "Вперёд",
  MoveCameraBackward: "Назад",
  RollCameraLeft: "Крен влево",
  RollCameraRight: "Крен вправо",
  RotateCameraLeft: "Поворот влево",
  RotateCameraRight: "Поворот вправо",
  RotateCameraUp: "Поворот вверх",
  RotateCameraDown: "Поворот вниз",
  IncreaseFOV: "Увеличить угол обзора",
  DecreaseFOV: "Уменьшить угол обзора",
};

const fields: Record<string, string[]> = {
  GENERAL: [...Object.keys(toggles), "DefaultNodeTime"],
  CAMERA_SETTINGS: Object.keys(speeds).slice(1),
  HOTKEYS: Object.keys(hotkeys),
};

export type Settings = Record<string, number>;

function validate(settings: Settings) {
  for (const key of Object.values(fields).flat()) {
    const n = settings[key];
    const valid = Object.hasOwn(toggles, key) ? n === 0 || n === 1
      : Object.hasOwn(hotkeys, key) ? Number.isInteger(n) && n >= 0 && n <= 255
      : Number.isFinite(n) && n > 0;
    if (!valid) throw new Error(`Проверьте значение ${key} в настройках Camera Toolkit.`);
  }
}

// Replace only the number. Preserve comments, CRLF, float suffixes and
// hand-edited settings in unrelated sections.
function mapIni(ini: string, edit: (key: string, value: string) => string) {
  let section = "";
  return ini.split("\n").map((line) => {
    const header = /^\s*\[(\w+)\]/.exec(line);
    if (header) section = header[1];
    const entry = /^(\s*(\w+)\s*=\s*)(\d+(?:\.\d+)?(?:e[+-]?\d+)?)(?=f?\s*(?:\/\/|[;#]|$))/i.exec(line);
    if (!entry || !Object.hasOwn(fields, section) || !fields[section].includes(entry[2])) return line;
    return entry[1] + edit(entry[2], entry[3]) + line.slice(entry[0].length);
  }).join("\n");
}

export function readSettings(ini: string): Settings {
  const values: Settings = {};
  mapIni(ini, (key, value) => {
    values[key] = Number(value);
    return value;
  });
  validate(values);
  return values;
}

export function writeSettings(ini: string, settings: Settings): string {
  validate(settings);
  return mapIni(ini, (key, value) => {
    const n = settings[key];
    if (n === Number(value)) return value;
    return Object.hasOwn(speeds, key) && Number.isInteger(n) ? n.toFixed(1) : String(n);
  });
}

const keyNames: Record<number, string> = {
  0: "Нет", 8: "Backspace", 9: "Tab", 13: "Enter", 16: "Shift", 17: "Ctrl", 18: "Alt",
  19: "Pause", 20: "Caps Lock", 27: "Esc", 32: "Пробел", 33: "Page Up", 34: "Page Down",
  35: "End", 36: "Home", 37: "←", 38: "↑", 39: "→", 40: "↓", 45: "Insert", 46: "Delete",
  186: ";", 187: "=", 188: ",", 189: "−", 190: ".", 191: "/", 192: "`", 219: "[", 220: "\\", 221: "]", 222: "'",
};

export function keyName(code: number): string {
  if (code >= 112 && code <= 135) return `F${code - 111}`;
  if ((code >= 48 && code <= 57) || (code >= 65 && code <= 90)) return String.fromCharCode(code);
  if (code >= 96 && code <= 105) return `Num ${code - 96}`;
  return keyNames[code] ?? `VK ${code}`;
}
