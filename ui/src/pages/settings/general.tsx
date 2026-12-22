import { useState } from "react";
import { Avatar, Button, Card, Select, SettingRow, Switch } from "@ui/kit";
import { useDesktopShell } from "@ui/data/shell-host";
import { openGuide } from "../quota/guide";
import { openProductTour } from "../tour/trigger";
import { isInteractiveDemoMode } from "../sources/demo-agent-bridge";
import { getGlobals, getSettingsHost, setMotionPreference, showView, useMotionPreference, useProfile, useTheme, type MotionPreference, type ThemePreference } from "@ui/data";
import { Block, Section } from "./search";
import { WidgetLayouts } from "./widgets";

const themes: { value: ThemePreference; label: string }[] = [{ value: "system", label: "跟随系统" }, { value: "light", label: "浅色" }, { value: "dark", label: "深色" }];
const motions: { value: MotionPreference; label: string }[] = [{ value: "system", label: "跟随系统" }, { value: "reduced", label: "减少动态" }, { value: "off", label: "关闭" }];

const STARTS = [["quota", "概览"], ["stats", "统计"], ["projects", "项目"], ["sessions", "会话"], ["sources", "Agent 管理"], ["settings", "设置"]].map(([value, label]) => ({ value, label }));
const START_KEY = "agentusage.startView";
const savedStart = () => { try { const v = localStorage.getItem(START_KEY); return v === "usage" || v === "cost" ? "stats" : v || "quota"; } catch { return "quota"; } };
const KEYS = [["Ctrl K", "快速切换会话、项目和页面"], ["Ctrl B", "显示或隐藏左侧菜单"], ["Ctrl Shift B", "显示或隐藏右侧概要"], ["Ctrl F", "在阅读的会话里查找"], ["Ctrl Enter", "在快速切换里并排打开"], ["Esc", "关闭弹窗，或清空搜索"]];

export function General({ onEditProfile }: { onEditProfile: () => void }) {
  const profile = useProfile(), theme = useTheme(), motion = useMotionPreference();
  const name = profile.name || "本机用户", [start, setStart] = useState(savedStart), shell = useDesktopShell();
  const changeStart = (value: string) => { setStart(value); try { localStorage.setItem(START_KEY, value); } catch { /* Stays the default next time. */ } };
  const canOpenGuide = Boolean(window.usageBridge || isInteractiveDemoMode());
  return <Section name="general" title="常规">
    <Block keywords="引导 首次 教程 使用 说明 连接 Agent 快速开始">
      <Card title="快速开始">
        <div>
          <SettingRow
            title="体验首次引导"
            description="逐页演练概览、统计、项目、会话、Agent 管理与设置的核心用法"
            control={<span data-settings-tour><Button variant="primary" size="compact" onClick={() => { openProductTour(); }}>{"体验首次引导"}</Button></span>}
          />
          {canOpenGuide ? (
            <SettingRow
              title="连接你的 Agent"
              description="扫描本机已安装的 Agent 并一步步连接额度账号"
              control={<span data-settings-guide><Button variant="secondary" size="compact" onClick={() => { showView("quota"); openGuide(); }}>{"连接额度账号"}</Button></span>}
            />
          ) : null}
        </div>
      </Card>
    </Block>
    <Block keywords={themes.map(item => item.label).join(" ") + " " + motions.map(item => item.label).join(" ")}>
      <Card title="外观与显示">
        <div>
          <SettingRow title="色彩外观" control={<Select value={theme} onChange={value => getSettingsHost().theme.set(value)} options={themes} aria-label="外观" />} />
          <SettingRow title="界面动效" control={<Select value={motion} onChange={setMotionPreference} options={motions} aria-label="界面动效" />} />
          <SettingRow title="启动时打开" control={<Select value={start} onChange={changeStart} options={STARTS} aria-label="启动时打开" />} />
        </div>
      </Card>
    </Block>
    {shell.state ? <Block keywords="托盘 开机 自启 后台 关闭窗口">
      <Card title="后台运行">
        <div data-settings-desktop>
          {shell.state.tray ? <SettingRow title="关闭窗口后留在托盘" control={<Switch labelHidden label="关闭窗口后留在托盘" checked={shell.state.closeToTray} onChange={value => shell.set({ closeToTray: value })} />} /> : null}
          <SettingRow title="开机时启动，留在托盘" description={shell.state.login.available ? undefined : "安装版才能设置"} control={<Switch labelHidden label="开机时启动，留在托盘" checked={shell.state.login.open} disabled={!shell.state.login.available} onChange={value => shell.set({ login: value })} />} />
        </div>
      </Card>
    </Block> : null}
    <WidgetLayouts />
    <Block keywords="快捷键 键盘">
      <Card title="快捷键">
        <div data-settings-keys>{KEYS.map(([keys, what]) => <SettingRow key={keys} title={what} control={<span className="text-caption tabular-nums text-muted-foreground">{keys}</span>} />)}</div>
      </Card>
    </Block>
    <Block>
      <Card title="个人资料">
        <div className="flex items-center justify-between gap-3" data-profile-summary>
          <div className="flex min-w-0 items-center gap-3">
            <Avatar initials={getGlobals().profileModel.initials(name)} label={name} tone={profile.tone} photo={profile.photo} size={40} />
            <div className="flex min-w-0 flex-col gap-1"><span className="truncate text-subtitle font-semibold text-foreground">{name}</span><span className="truncate text-caption text-muted-foreground">{profile.bio}</span></div>
          </div>
          <Button variant="secondary" className="shrink-0" onClick={onEditProfile}>编辑资料</Button>
        </div>
      </Card>
    </Block>
  </Section>;
}
