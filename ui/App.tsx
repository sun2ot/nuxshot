import { host, Image, mount, Scroll, signal, Text, View } from "nsh";
import { Button, ShortcutInput, Switch } from "nsh/base";
import {
  acceptsSaveResult,
  errorText,
  type LaunchCommand,
  type Preferences,
  type SaveResult,
  type Settings,
  updatePreference,
} from "./model";
type HostApi = {
  save(settings: Settings): Promise<SaveResult>;
  chooseDirectory(): Promise<string | null>;
  launch(command: LaunchCommand): Promise<unknown>;
};
type PlatformStatus = {
  session: string;
  capture: string;
  capture_backend?: string;
  shortcuts: string;
  tray: string;
  architecture: string;
  capabilities?: string[];
};
const params = host.params as {
  settings: Settings;
  defaults: Settings;
  logo: string;
  version: string;
  tray: boolean;
  shortcutWarning?: string;
  platform?: PlatformStatus;
  shortcuts: { label: string; description: string }[];
};
const platform: PlatformStatus = params.platform ?? {
  session: "未知会话",
  capture: "自动探测",
  shortcuts: "未检测",
  tray: "未检测",
  architecture: "provider host",
};
const windows = platform.session === "Windows";
const draft = signal(params.settings);
const page = signal(0);
const revision = signal(0);
const message = signal("");
const warning = signal(params.shortcutWarning ?? "");
const error = signal("");
const saving = signal(false);
const busyAction = signal("");
const names = ["通用", "截图与标注", "贴图与识别", "长截图", "快捷键"];
const quickActions: { title: string; command: LaunchCommand }[] = [
  { title: "区域截图", command: "capture" },
  { title: "全屏", command: "full" },
  { title: "活动窗口", command: "window" },
  { title: "延迟截图", command: "delay" },
  { title: "贴图", command: "pin" },
];
const descriptions = [
  "保存位置、通知和托盘行为",
  "选区辅助、指针和默认标注",
  "贴图缩放、透明度和文字识别",
  "滚动拼接的采样与停顿策略",
  "全局快捷键与桌面注册",
];
const colors = [
  "#ff525d",
  "#ffb832",
  "#1bd79a",
  "#3994ff",
  "#a97aff",
  "#fafafa",
  "#121826",
];
const prefs = () => draft().preferences;
const api: HostApi = {
  save: (settings) => host.call("save", settings) as Promise<SaveResult>,
  chooseDirectory: () => host.call("directory") as Promise<string | null>,
  launch: (command) => host.call("launch", command),
};
host.on("shortcuts", (value: unknown) => {
  warning.set(typeof value === "string" ? value : String(value));
});

function change<K extends keyof Preferences>(key: K, value: Preferences[K]) {
  draft.set(updatePreference(draft(), key, value));
  revision.set(revision() + 1);
  message.set("有未保存的修改");
  error.set("");
}
async function save() {
  const submitted = draft();
  const submittedRevision = revision();
  saving.set(true);
  try {
    const result = await api.save(submitted);
    warning.set(result.warning || "");
    error.set("");
    if (acceptsSaveResult(submittedRevision, revision())) {
      draft.set(result.settings);
      message.set("设置已保存");
    }
  } catch (reason: unknown) {
    error.set(errorText(reason));
    message.set("保存失败，请检查设置后重试");
  } finally {
    saving.set(false);
  }
}
async function chooseFolder() {
  try {
    const path = await api.chooseDirectory();
    if (path) change("directory", path);
  } catch (reason: unknown) {
    error.set(errorText(reason));
  }
}
async function launch(command: LaunchCommand) {
  if (busyAction()) return;
  busyAction.set(command);
  error.set("");
  const title =
    quickActions.find((item) => item.command === command)?.title ?? command;
  message.set("正在启动 " + title);
  try {
    await api.launch(command);
    message.set("已启动 " + title);
  } catch (reason: unknown) {
    error.set(errorText(reason));
    message.set("操作失败，请稍后重试");
  } finally {
    busyAction.set("");
  }
}

const row =
  "flex-row items-center justify-between gap-3 min-h-[62px] border-b border-[#edf0f6]";
const label = "text-sm font-medium text-[#202943]";
const quiet = "text-xs text-[#64748b]";
const chip =
  "px-3 h-8 rounded-lg items-center justify-center hover:bg-[#e6e8fb]";
const active = "bg-[#e7e7ff] text-[#4338ca]";
const card = "rounded-xl border border-[#e6e9f2] bg-[#fafbff] p-4";

function Toggle(props: { title: string; field: keyof Preferences }) {
  return (
    <View class={row}>
      <Text class={label}>{props.title}</Text>
      <Switch
        testID={props.field}
        accessibilityLabel={props.title}
        checked={!!prefs()[props.field]}
        onChange={({ checked }: { checked: boolean }) =>
          change(props.field, checked as Preferences[typeof props.field])
        }
        trackClass="w-11 h-6 p-[3px] rounded-full bg-[#c8cfdd] checked:bg-[#5145ee]"
        thumbClass="w-[18px] h-[18px] bg-white rounded-full checked:translate-x-5"
      />
    </View>
  );
}
function Choice(props: {
  title: string;
  field: keyof Preferences;
  options: (number | string)[];
  labels?: string[];
  unit?: string;
}) {
  return (
    <View class={row}>
      <Text class={label}>{props.title}</Text>
      <View class="flex-row rounded-xl bg-[#f4f5fa] p-1">
        {props.options.map((value, i) => (
          <Button
            accessibilityLabel={
              props.title +
              ": " +
              (props.labels?.[i] ?? String(value) + (props.unit ?? ""))
            }
            class={chip + (prefs()[props.field] === value ? " " + active : "")}
            onPress={() =>
              change(props.field, value as Preferences[typeof props.field])
            }
          >
            <Text
              class={
                prefs()[props.field] === value
                  ? "text-xs font-semibold text-[#4338ca]"
                  : quiet
              }
            >
              {props.labels?.[i] ?? String(value) + (props.unit ?? "")}
            </Text>
          </Button>
        ))}
      </View>
    </View>
  );
}
function PlatformCard() {
  return (
    <View class={card + " gap-3 mb-4"}>
      <View class="flex-row items-center justify-between">
        <View class="gap-1">
          <Text class="text-sm font-semibold text-[#202943]">当前桌面后端</Text>
          <Text class={quiet}>平台能力通过 host 统一编排</Text>
        </View>
        <View class="rounded-full bg-[#e7e7ff] px-3 py-1">
          <Text class="text-xs font-semibold text-[#4338ca]">
            {platform.session}
          </Text>
        </View>
      </View>
      {platform.capture_backend ? (
        <View class="rounded-lg bg-[#f3f4ff] px-3 py-2">
          <Text class="text-xs text-[#4338ca]">
            {"实际截图后端 · " + platform.capture_backend}
          </Text>
        </View>
      ) : null}
      <View class="flex-row gap-4">
        <View class="flex-1 gap-1">
          <Text class="text-xs uppercase text-[#94a3b8]">截图</Text>
          <Text class="text-xs text-[#475569]">{platform.capture}</Text>
        </View>
        <View class="flex-1 gap-1">
          <Text class="text-xs uppercase text-[#94a3b8]">快捷键</Text>
          <Text class="text-xs text-[#475569]">{platform.shortcuts}</Text>
        </View>
      </View>
      <View class="flex-row gap-4">
        <View class="flex-1 gap-1">
          <Text class="text-xs uppercase text-[#94a3b8]">托盘</Text>
          <Text class="text-xs text-[#475569]">{platform.tray}</Text>
        </View>
        <View class="flex-1 gap-1">
          <Text class="text-xs uppercase text-[#94a3b8]">架构</Text>
          <Text class="text-xs text-[#475569]">{platform.architecture}</Text>
        </View>
      </View>
      {platform.capabilities?.length ? (
        <Text class={quiet}>
          {"可用能力 " + platform.capabilities.length + " 项"}
        </Text>
      ) : null}
    </View>
  );
}
function General() {
  return (
    <View>
      <PlatformCard />
      <View class={row}>
        <View class="flex-1 gap-1">
          <Text class={label}>截图保存目录</Text>
          <Text class={quiet}>
            {prefs().directory || "系统图片目录 / NuxShot"}
          </Text>
        </View>
        <Button class={chip} onPress={() => change("directory", "")}>
          <Text class={quiet}>默认</Text>
        </Button>
        <Button class={chip + " bg-[#eef0ff]"} onPress={chooseFolder}>
          <Text class="text-sm text-[#4338ca]">选择目录</Text>
        </Button>
      </View>
      <Toggle field="auto_save" title="复制图片时同时保存 PNG" />
      <Toggle field="notifications" title="显示保存与识别成功通知" />
      <Toggle field="tray_capture" title="左键点击托盘直接截图" />
      <Choice
        title="延迟截图"
        field="delay"
        options={[1, 3, 5, 10]}
        unit=" 秒"
      />
      <Button
        class={chip + " self-start mt-4 bg-[#f4f5fa]"}
        onPress={() => launch("pictures")}
      >
        <Text class={label}>打开已保存的截图</Text>
      </Button>
    </View>
  );
}
function Capture() {
  return (
    <View>
      <Toggle title="框选时显示放大镜" field="magnifier" />
      <Toggle title="单击自动吸附选区" field="snap" />
      <Toggle title={windows ? "包含鼠标指针（长截图除外）" : "包含鼠标指针（KWin，长截图除外）"} field="cursor" />
      <Toggle title={windows ? "截取活动窗口时保留边框" : "截取活动窗口时保留边框（KWin）"} field="decoration" />
      <View class={row}>
        <Text class={label}>默认标注颜色</Text>
        <View class="flex-row gap-2">
          {colors.map((color, i) => (
            <Button
              accessibilityLabel={"标注颜色 " + (i + 1)}
              class="rounded-full p-[3px] border-2"
              style={{ borderColor: prefs().ink === i ? "#5145ee" : "#edf0f6" }}
              onPress={() => change("ink", i)}
            >
              <View
                class="w-5 h-5 rounded-full"
                style={{ backgroundColor: color }}
              />
            </Button>
          ))}
        </View>
      </View>
      <Choice
        title="默认线宽"
        field="weight"
        options={[1, 2, 3, 5, 8, 12]}
        unit=" px"
      />
    </View>
  );
}
function Pin() {
  return (
    <View>
      <Choice
        title="贴图初始缩放"
        field="zoom"
        options={[50, 75, 100, 125, 150]}
        unit="%"
      />
      <Choice
        title="贴图不透明度"
        field="opacity"
        options={[40, 60, 80, 100]}
        unit="%"
      />
      <Choice
        title="文字识别语言"
        field="language"
        options={["auto", "chi_sim", "chi_tra", "eng"]}
        labels={["自动", "简体中文", "繁体中文", "英语"]}
      />
      <Text class={quiet + " mt-4"}>
        {windows ? "使用 Windows 本地 OCR。自动模式跟随系统语言；缺少语言请在 Windows 语言选项中安装文字识别。" : "自动模式使用本机已安装的中英文 Tesseract 语言包。"}
      </Text>
    </View>
  );
}
function LongShot() {
  return (
    <View>
      <Choice
        title="停止滚动后完成"
        field="scroll_pause"
        options={[2, 3, 5, 8]}
        unit=" 秒"
      />
      <Choice
        title="采样间隔"
        field="scroll_interval"
        options={[60, 80, 120, 200]}
        unit=" ms"
      />
      <Text class={quiet + " mt-4"}>
        框选后点击工具栏的长截图，缓慢向下滚动。预览显示拼接末尾，左键完成，右键取消。
      </Text>
    </View>
  );
}
function Shortcuts() {
  return (
    <View>
      {params.shortcuts.map((action, i) => (
        <View class={row}>
          <View class="gap-1 flex-1">
            <Text class={label}>{action.label}</Text>
            <Text class={quiet}>{action.description}</Text>
          </View>
          <ShortcutInput
            testID={"shortcut-" + i}
            accessibilityLabel={action.label}
            value={draft().shortcuts[i]}
            class="w-[184px] h-10 rounded-lg border border-[#dfe4f2] bg-[#f7f8fd] items-center justify-center text-sm text-[#27335a] focus:border-[#5145ee]"
            placeholder="未设置"
            onChange={({ value }: { value: string }) => {
              const shortcuts = draft().shortcuts.slice();
              shortcuts[i] = value;
              revision.set(revision() + 1);
              draft.set({ ...draft(), shortcuts });
              message.set("有未保存的修改");
              error.set("");
            }}
          />
        </View>
      ))}
      <Text class={quiet + " mt-4"}>
        点击按键框录制组合键，Esc 取消，Backspace 清除。
      </Text>
      {windows ? null : (
        <Button
          class={chip + " self-start mt-3 bg-[#f4f5fa]"}
          onPress={() => launch("kde")}
        >
          <Text class={label}>KDE 系统快捷键</Text>
        </Button>
      )}
    </View>
  );
}
function App() {
  return (
    <View class="flex-1 flex-row bg-[#f6f7fb]">
      <View class="w-[192px] bg-white p-5 gap-2 border-r border-[#e6e9f2]">
        <View class="flex-row items-center gap-3 mt-2 mb-6">
          <Image src={params.logo} class="w-10 h-10" />
          <Text class="font-bold text-xl text-[#202943]">NuxShot</Text>
        </View>
        {names.map((name, i) => (
          <Button
            testID={"page-" + i}
            accessibilityLabel={"设置页 " + name}
            class={
              "h-11 justify-center rounded-xl px-4 hover:bg-[#f1f3fb] " +
              (page() === i ? active : "")
            }
            onPress={() => page.set(i)}
          >
            <Text
              class={
                page() === i
                  ? "text-sm font-semibold text-[#4338ca]"
                  : "text-sm text-[#475569]"
              }
            >
              {name}
            </Text>
          </Button>
        ))}
        <View class="flex-1" />
        <Text class={quiet}>
          {params.tray ? "关闭窗口后驻留托盘" : "当前桌面托盘不可用"}
        </Text>
        <Text class={quiet}>{"NuxShot  " + params.version}</Text>
      </View>
      <View class="flex-1 p-6 gap-4">
        <View class="flex-row items-center gap-2" accessibilityLabel="快速操作">
          {quickActions.map(({ title, command }, i) => (
            <Button
              accessibilityLabel={title}
              disabled={!!busyAction()}
              class={
                "flex-1 h-10 items-center justify-center rounded-xl active:opacity-70 " +
                (i === 0
                  ? "bg-[#5145ee] hover:bg-[#4338ca]"
                  : "bg-[#e9ecf6] hover:bg-[#dfe3f2]")
              }
              onPress={() => launch(command)}
            >
              <Text
                class={i === 0 ? "text-sm font-semibold text-white" : label}
              >
                {busyAction() === command ? "启动中…" : title}
              </Text>
            </Button>
          ))}
        </View>
        <View class="mt-2 gap-1">
          <Text class="text-xl font-bold text-[#172033]">{names[page()]}</Text>
          <Text class={quiet}>{descriptions[page()]}</Text>
        </View>
        <Scroll
          class="flex-1 bg-white rounded-2xl border border-[#e6e9f2]"
          contentStyle={{ padding: 18 }}
        >
          {page() === 0 ? (
            <General />
          ) : page() === 1 ? (
            <Capture />
          ) : page() === 2 ? (
            <Pin />
          ) : page() === 3 ? (
            <LongShot />
          ) : (
            <Shortcuts />
          )}
        </Scroll>
        {warning() ? (
          <View class="rounded-lg border border-[#f5d08a] bg-[#fff9eb] px-3 py-2">
            <Text class="text-xs text-[#a16207]">{warning()}</Text>
          </View>
        ) : null}
        {error() ? (
          <View
            class="rounded-lg border border-[#f3b4b4] bg-[#fff1f1] px-3 py-2"
            accessibilityLabel="错误信息"
          >
            <Text class="text-xs text-[#b42318]">{error()}</Text>
          </View>
        ) : null}
        <View class="flex-row items-center gap-2">
          <Text class={quiet + " flex-1"}>{message() || "所有设置已保存"}</Text>
          <Button
            class={chip}
            disabled={saving()}
            onPress={() => {
              draft.set(params.defaults);
              revision.set(revision() + 1);
              message.set("已恢复所有默认值，保存后生效");
              error.set("");
            }}
          >
            <Text class={quiet}>恢复默认</Text>
          </Button>
          <Button
            testID="settings-save"
            disabled={saving()}
            onPress={save}
            class="h-10 px-5 rounded-xl justify-center bg-[#5145ee] hover:bg-[#4338ca] disabled:opacity-50"
          >
            <Text class="text-sm font-semibold text-white">
              {saving() ? "保存中…" : "保存并应用"}
            </Text>
          </Button>
        </View>
      </View>
    </View>
  );
}
mount(App);
