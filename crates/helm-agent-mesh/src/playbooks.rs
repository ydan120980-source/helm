//! Built-in & hot-reloadable community Playbooks + Apple UI/Motion visual rubrics
//! + non-invasive DOM audit probe script exposed directly via Helm MCP Resources & Prompts.

use crate::models::PlaybookEntry;
use std::fs;
use std::path::{Path, PathBuf};

pub const PLAYBOOKS_DIR_NAME: &str = "playbooks";

pub const APPLE_MOTION_RUBRIC_MD: &str = r#"# Apple 级前端视觉、动效与字体把关红线（Helm 标准）

> 本规范面向外部 Agent 在真实浏览器中执行 `review-frontend-visual` 精审时严格对照使用。

## 1. 表面平滑度与质感（彻底去 AI 模板味）
- **同心圆角**：嵌套容器严格遵守 `innerRadius = max(0, outerRadius - padding)`，杜绝圆角不齐或毛糙缝隙。
- **精细边线**：使用低透明度 `rgba` 或 `hairline` 极细分隔，禁止高对比粗实线边框与双层贴边边框；列表卡片优先透明底 + 极细分隔，避免脏暗色块堆叠。
- **材质层次**：透视磨砂（`backdrop-filter: blur() saturate()`）严禁浅色半透明叠浅色半透明导致洗白；粘性顶栏与滚动容器边缘用柔和渐隐而非生硬横线。
- **防布局跳动**：悬停（hover）或动态数据刷新时**严禁改变容器高度/行数或左右横跳**（图例采用固定槽位网格，悬浮胶囊强制 `whitespace-nowrap w-max` + 同步测量防贴边折行裁切）。

## 2. 物理弹簧动效与可打断铁律
| 场景 | 阻尼 / Bounce | 响应时间 (response) | 约束要点 |
| :--- | :--- | :--- | :--- |
| 微反馈（按压 / 开关 / 分段） | `damping 1.0 (bounce: 0)` | `0.15–0.25s` | `pointerdown` 即时反馈（`<=100ms`，如 `scale(0.97)`） |
| 常规 UI 状态（弹窗 / Tab / 折叠） | `damping 1.0 (bounce: 0)` | `0.28–0.38s` | 临界阻尼干脆收敛，严禁无故弹簧回弹抖动 |
| 手势拖拽 / 抽屉 / Sheet 甩动 | `damping 0.80–0.85 (bounce: 0.15–0.20)` | `0.30–0.42s` | 仅当手势携带真实速度动量时允许轻度过冲 |
| 大布局重排 / 分栏切换 | `damping 1.0 (bounce: 0)` | `0.35–0.45s` | 仅动画 `transform` / `opacity`，严禁 `transition: all` |

- **100% 中途可打断**：从当前实时值平滑接管，绝不锁死用户点击输入。
- **减弱动效降级**：尊重 `prefers-reduced-motion: reduce`（降级为 `150–200ms` 淡入淡出）与高对比度模式。

## 3. 字体绝对清晰与统一
- 锁定全站统一系统/品牌字体栈，严禁意外回退到宋体/Arial。
- **字号联动字距与行高**：大标题（`>=32px`）微负字距 `-0.02~-0.03em` / 行高 `1.08–1.25`；正文（`14–16px`）字距 `0~-0.005em` / 行高 `1.45–1.65`；微标签（`11–13px`）微正字距 `+0.01~+0.03em`。
- **所有动态数字/金额/时间/计数强制 `font-variant-numeric: tabular-nums`**。
- 正文 `>=13px`、最小标签 `>=11px`，AA+ 对比度，按钮与徽章文案不意外折行或顶部裁切。

## 4. 必测矩阵（严禁只看桌面单一态）
- 视口：`1440×900`（宽桌面） / `1280×800`（窄桌面） / 若支持响应式则含 `390×844`
- 主题：浅色（Light） + 深色（Dark）
- 状态：默认态 + 悬停边界态（最左/最右数据点与按钮） + 展开/抽屉态 + 空/报错/长文案边界态
"#;

pub const DOM_AUDIT_PROBE_JS: &str = r#"(() => {
  const vw = window.innerWidth;
  const vh = window.innerHeight;
  const docOverflowX = Math.max(0, document.documentElement.scrollWidth - vw);
  const offscreen = [];
  const clipped = [];
  const layoutTransitions = [];
  const tinyText = [];
  const smallTargets = [];
  const brokenImages = [];
  const nonTabularNums = [];
  const interactiveRects = [];

  const isVisible = (el) => {
    if (el.classList && el.classList.contains('sr-only')) return false;
    const s = getComputedStyle(el);
    if (s.display === 'none' || s.visibility === 'hidden' || parseFloat(s.opacity) === 0) return false;
    const r = el.getBoundingClientRect();
    if (r.width <= 1.5 && r.height <= 1.5 && (s.overflow === 'hidden' || s.clip === 'rect(0px, 0px, 0px, 0px)')) return false;
    return r.width > 0.5 && r.height > 0.5;
  };

  for (const el of document.querySelectorAll('*')) {
    if (!isVisible(el)) continue;
    const s = getComputedStyle(el);
    const r = el.getBoundingClientRect();
    const label = (el.tagName.toLowerCase() + (el.id ? '#' + el.id : '') +
      (typeof el.className === 'string' && el.className.trim() ? '.' + el.className.trim().split(/\s+/).slice(0, 2).join('.') : ''));

    if (r.right > vw + 2 && r.left < vw) offscreen.push({ label, right: Math.round(r.right), vw });

    const ovx = s.overflowX, ovy = s.overflowY;
    const intentionalTruncate = s.textOverflow === 'ellipsis' || s.webkitLineClamp !== 'none';
    if (!intentionalTruncate && (ovx === 'hidden' || ovx === 'clip' || ovy === 'hidden' || ovy === 'clip')) {
      if (el.scrollWidth - el.clientWidth > 3 || el.scrollHeight - el.clientHeight > 3) {
        clipped.push({ label, sw: el.scrollWidth, cw: el.clientWidth, sh: el.scrollHeight, ch: el.clientHeight });
      }
    }

    const tp = s.transitionProperty || '';
    if (s.transitionDuration !== '0s' && /\b(all|width|height|top|left|right|bottom|margin|padding)\b/.test(tp)) {
      layoutTransitions.push({ label, transitionProperty: tp });
    }

    const fs = parseFloat(s.fontSize);
    if (fs > 0 && fs < 11 && el.childNodes.length === 1 && el.childNodes[0].nodeType === 3 && el.textContent.trim()) {
      tinyText.push({ label, fontSize: fs, text: el.textContent.trim().slice(0, 24) });
    }

    if (el.matches('button,a,[role="button"],[role="tab"],input,select')) {
      if (r.height < 26 || r.width < 26) smallTargets.push({ label, w: Math.round(r.width), h: Math.round(r.height) });
      interactiveRects.push({ label, r });
    }

    if (el.tagName === 'IMG' && (!el.complete || el.naturalWidth === 0)) {
      brokenImages.push({ label, src: el.getAttribute('src') || '' });
    }

    if (el.childNodes.length === 1 && el.childNodes[0].nodeType === 3) {
      const txt = el.textContent.trim();
      if (/^[\$￥¥€+-]?\d[\d,.:%/-]{2,}$/.test(txt) && !(s.fontVariantNumeric || '').includes('tabular-nums')) {
        nonTabularNums.push({ label, text: txt });
      }
    }
  }

  let overlapCount = 0;
  for (let i = 0; i < Math.min(interactiveRects.length, 120); i++) {
    for (let j = i + 1; j < Math.min(interactiveRects.length, 120); j++) {
      const a = interactiveRects[i].r, b = interactiveRects[j].r;
      const ox = Math.min(a.right, b.right) - Math.max(a.left, b.left);
      const oy = Math.min(a.bottom, b.bottom) - Math.max(a.top, b.top);
      if (ox > 4 && oy > 4) overlapCount++;
    }
  }

  return {
    viewport: vw + 'x' + vh,
    docOverflowX,
    offscreenCount: offscreen.length,
    clippedCount: clipped.length,
    layoutTransitionCount: layoutTransitions.length,
    tinyTextCount: tinyText.length,
    smallTargetCount: smallTargets.length,
    brokenImageCount: brokenImages.length,
    overlapCount,
    nonTabularNumCount: nonTabularNums.length,
    samples: {
      offscreen: offscreen.slice(0, 8),
      clipped: clipped.slice(0, 8),
      layoutTransitions: layoutTransitions.slice(0, 8),
      tinyText: tinyText.slice(0, 8),
      smallTargets: smallTargets.slice(0, 8),
      nonTabularNums: nonTabularNums.slice(0, 8),
    },
  };
})();
"#;

pub fn builtin_playbooks() -> Vec<PlaybookEntry> {
    vec![
        PlaybookEntry {
            id: "review-frontend-visual".to_owned(),
            title: "前端 UI · Motion · 字体独立精审".to_owned(),
            category: "visual".to_owned(),
            description: "6 维独立只读前端审查闭环（实渲染 + DOM 量化探针 + Apple 动效/字体/防裁切红线，上限 4 轮）".to_owned(),
            builtin: true,
            mcp_uri: "helm://playbooks/review-frontend-visual".to_owned(),
            tags: vec!["frontend".to_owned(), "ui".to_owned(), "motion".to_owned(), "typography".to_owned(), "apple".to_owned()],
            author: Some("Helm Built-in".to_owned()),
            source_url: None,
            file_path: None,
            content: r#"# 前端 UI · Motion · 字体独立精审剧本（review-loop-frontend）

## 角色与铁律
1. **只读审查隔离**：审查阶段严禁直接改代码；先出结构化 Fix Ledger，再由主线程修根因 + 同类项清扫，最后由审查者独立复验。
2. **先证据后结论**：每条发现必须锚定 `file:line` 或 `视口 + 深浅色 + 实测现象 vs 预期 + 验收条件`。
3. **诚实覆盖**：未能在真实浏览器渲染测试的项一律写入 `unverifiedScope`，严禁虚报通过。
4. **分级门禁**：仅 `P0 / P1` 阻断签核；`P3` 风格偏好绝不阻断或触发新轮次；同一缺陷连败 2 轮触发同缺陷熔断升级人工决策。

## 标准执行流（与 Helm MCP 联动）
1. 调用 `helm_get_project_context` 与 `helm_run_checks(tier="quick")` 获取改动范围与内置静态视觉红线（`builtin-ui-visual-audit`）。
2. 读取 `helm://visual/apple-motion-rubric` 与 `helm://visual/dom-audit.js`。
3. 在真实浏览器中覆盖 `1440×900` / `1280×800` × 浅色/深色 × 悬停态与展开态，执行 `dom-audit.js` 并截图目测（Look-and-Fix）：
   - 检查布局跳动（CLS / 图例跳行 / 按钮抖动）、悬浮胶囊贴边折行与顶部裁切；
   - 检查表面平滑度（同心圆角、极细边线、无违和色块叠加）；
   - 检查动效弹簧参数、可打断性与 `prefers-reduced-motion`；
   - 检查字体统一、`tabular-nums` 与对比度。
4. 调用 `helm_review_submit_ledger` 把 `P0–P3` 发现、DOM 探针指标与截图路径回传 Helm 代码检查。
5. 修复后调用 `helm_review_submit_receipt` 提交根因与同类项清扫回执，复验清零后调用 `helm_review_signoff`。
"#.to_owned(),
        },
        PlaybookEntry {
            id: "review-release".to_owned(),
            title: "发版与里程碑全量独立终审".to_owned(),
            category: "review".to_owned(),
            description: "7 道发版门禁（生产构建、全量测试、视觉终审、过时文案清扫、回滚安全与 GO/NO-GO 签核，上限 3 轮）".to_owned(),
            builtin: true,
            mcp_uri: "helm://playbooks/review-release".to_owned(),
            tags: vec!["release".to_owned(), "signoff".to_owned(), "e2e".to_owned(), "go-no-go".to_owned()],
            author: Some("Helm Built-in".to_owned()),
            source_url: None,
            file_path: None,
            content: r#"# 发版与里程碑独立终审剧本（review-loop-release）

## 7 道强制门禁（Test What Ships）
1. **需求追溯**：逐项对照任务契约与验收清单，无静默缩水。
2. **生产构建产物**：实测生产 build/打包产物（而非仅 dev 模式），确认体积门禁与零调试残留。
3. **全量测试与回归**：调用 `helm_run_checks(tier="full")` 核查诚实 5 态，宿主环境受限项单列在 `unverifiedScope`。
4. **前端视觉终审**：若有 UI 改动，按 `review-frontend-visual` 验证多视口、深浅色与零裁切。
5. **后端迁移与回滚安全**：检查数据目录/升级器/配置兼容与一键回滚路径。
6. **文档与过时声明清扫**：全仓检索被推翻的旧计数、旧“暂无/做不到”表述与临时产物残留。
7. **过期编译产物核查**：调用 `helm_scan_stale_artifacts` 确认无多 GB 临时编译目录遗留。

## 最终签核标准
- `GO`：P0=0, P1=0, 零回归，且无高危未验项。
- `CONDITIONAL GO`：本地可验全部通过，仅余明确列出的外部/真机项在 `unverifiedScope`。
- `NO-GO`：存在未闭环 P0/P1、构建失败或新回归。
调用 `helm_review_signoff` 写入终审结论。
"#.to_owned(),
        },
        PlaybookEntry {
            id: "review-backend".to_owned(),
            title: "后端 · CLI · MCP · 并发安全审查".to_owned(),
            category: "review".to_owned(),
            description: "6 维后端深度审计：接口契约、并发取消、跨平台容错、资源/进程归属、脱敏与真实路径执行（上限 4 轮）".to_owned(),
            builtin: true,
            mcp_uri: "helm://playbooks/review-backend".to_owned(),
            tags: vec!["backend".to_owned(), "rust".to_owned(), "concurrency".to_owned(), "security".to_owned()],
            author: Some("Helm Built-in".to_owned()),
            source_url: None,
            file_path: None,
            content: r#"# 后端与系统核心独立审查剧本（review-loop-backend）

## 6 维核查重点
1. **契约与 Schema**：IPC / MCP / JSON 持久化向前兼容，缺省字段安全反序列化，无破坏性漂移。
2. **状态机与并发取消**：排查竞态、锁顺序、死锁、取消令牌生效与重复唤醒风暴。
3. **跨平台与边界容错**：Windows 路径、中文路径、文件占用、权限异常与断网降级。
4. **资源归属与敏感脱敏**：无僵尸子进程（Win32 Job Object 托管）、无内存/句柄/临时编译目录泄漏、日志与交接单零明文密钥。
5. **架构依赖方向**：检查是否违背单向分层或绕过公共边界层。
6. **真实执行证据**：拒绝用纯 Mock 冒充真实路径，通过 `helm_run_checks` 与实跑命令提供可复现输出，最后经 `helm_review_submit_ledger` 回传 Helm。
"#.to_owned(),
        },
        PlaybookEntry {
            id: "review-fast".to_owned(),
            title: "小增量 Diff 与热修快速审查".to_owned(),
            category: "review".to_owned(),
            description: "2 轮轻量闭环：聚焦本次 Diff 目标贴合、直接爆炸半径、同类项一致与最小冒烟验证".to_owned(),
            builtin: true,
            mcp_uri: "helm://playbooks/review-fast".to_owned(),
            tags: vec!["fast".to_owned(), "diff".to_owned(), "hotfix".to_owned()],
            author: Some("Helm Built-in".to_owned()),
            source_url: None,
            file_path: None,
            content: r#"# 小增量与热修快速审查剧本（review-loop-fast · 上限 2 轮）

1. 调用 `helm_get_project_context` 与 `helm_check_path_guard` 确认改动严格落在预期范围。
2. 仅围绕本次 Diff 审计 4 项：目标贴合度、空值/异常边界、全仓同类项是否一并修齐、最小真实路径冒烟。
3. 严禁顺手扩大重构面，严禁以 P3 风格偏好阻断。
4. 通过 `helm_review_submit_ledger` 与 `helm_review_signoff` 快速闭环。
"#.to_owned(),
        },
        PlaybookEntry {
            id: "vibe-hygiene-cleanup".to_owned(),
            title: "Vibe Coding 一键体检与过期产物瘦身".to_owned(),
            category: "cleanup".to_owned(),
            description: "面向 Vibe Coding 场景：自动盘点代码质量红线与多 GB 过期编译产物（target/dist/缓存），两步安全清理不误删源码".to_owned(),
            builtin: true,
            mcp_uri: "helm://playbooks/vibe-hygiene-cleanup".to_owned(),
            tags: vec!["vibe-coding".to_owned(), "cleanup".to_owned(), "artifacts".to_owned(), "beginner".to_owned()],
            author: Some("Helm Built-in".to_owned()),
            source_url: None,
            file_path: None,
            content: r#"# Vibe Coding 一键体检与过期产物瘦身剧本

## 目标
帮助正在快速 Vibe Coding 的开发者无痛解决两大隐形债务：**代码质量失控** 与 **磁盘被过期编译产物吃满**。

## 执行步骤（通过 Helm MCP 全自动协同）
1. **空间与过期产物审计**：调用 `helm_scan_stale_artifacts` 盘点当前项目及历史孤儿目录（`target/`、`dist/`、`.next/`、`.cache/`、`helm-gov-cargo-*` 等），按体积倒序向用户汇报可安全释放的空间与正在被进程占用的跳过项。
2. **两步安全清理**：先调用 `helm_clean_stale_artifacts(dry_run=true)` 展示将清理的精确目录清单（绝不含源码、用户数据或占用中目录）；经用户确认后再传 `dry_run=false` 执行清理并核对释放字节数。
3. **快速代码体检**：调用 `helm_run_checks(tier="quick")` 与 `helm_doctor_inspect`，用通俗中文总结发现的风险（密钥泄露、循环依赖、前端动效红线、未配护栏）并给出下一步一键修复建议。
"#.to_owned(),
        },
        PlaybookEntry {
            id: "ui-motion-reference".to_owned(),
            title: "Apple 级 UI / Motion / 字体 / 悬停实战速查".to_owned(),
            category: "visual".to_owned(),
            description: "沉淀前端表面平滑度、弹簧物理曲线、字号字距行高矩阵与零抖动悬停设计参考，随时查阅或供 Agent 照表验收".to_owned(),
            builtin: true,
            mcp_uri: "helm://visual/apple-motion-rubric".to_owned(),
            tags: vec!["apple-design".to_owned(), "spring".to_owned(), "motion".to_owned(), "typography".to_owned(), "hover".to_owned()],
            author: Some("Helm Visual Guide".to_owned()),
            source_url: None,
            file_path: None,
            content: APPLE_MOTION_RUBRIC_MD.to_owned(),
        },
    ]
}

pub fn user_playbooks_dir(data_root: &Path) -> PathBuf {
    data_root.join(PLAYBOOKS_DIR_NAME)
}

fn sanitize_playbook_id(raw: &str) -> Option<String> {
    let clean: String = raw
        .trim()
        .to_ascii_lowercase()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect();
    let trimmed = clean.trim_matches('-').to_owned();
    if trimmed.is_empty()
        || trimmed.len() > 64
        || crate::store_io::is_windows_reserved_name(&trimmed)
    {
        None
    } else {
        Some(trimmed)
    }
}

fn parse_frontmatter(raw: &str) -> (serde_json::Map<String, serde_json::Value>, String) {
    let mut meta = serde_json::Map::new();
    let normalized = raw.replace("\r\n", "\n");
    if !normalized.starts_with("---\n") {
        return (meta, normalized);
    }
    let rest = &normalized[4..];
    let Some(end_idx) = rest.find("\n---") else {
        return (meta, normalized);
    };
    let fm = &rest[..end_idx];
    let body = rest[end_idx + 4..].trim_start_matches('\n').to_owned();
    for line in fm.lines() {
        let Some((k, v)) = line.split_once(':') else {
            continue;
        };
        let key = k.trim().to_ascii_lowercase();
        let val = v.trim().trim_matches('"').trim_matches('\'').to_owned();
        if !key.is_empty() && !val.is_empty() {
            meta.insert(key, serde_json::Value::String(val));
        }
    }
    (meta, body)
}

fn load_playbooks_from_dir(dir: &Path, out: &mut Vec<PlaybookEntry>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.extension()
                    .and_then(|s| s.to_str())
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("md"))
        })
        .collect();
    files.sort();

    for path in files.into_iter().take(64) {
        let Ok(meta_fs) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta_fs.file_type().is_symlink() || meta_fs.len() > 256 * 1024 {
            continue;
        }
        let Ok(raw) = fs::read_to_string(&path) else {
            continue;
        };
        let (fm, body) = parse_frontmatter(&raw);
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("custom");
        let id = fm
            .get("id")
            .and_then(|v| v.as_str())
            .and_then(sanitize_playbook_id)
            .or_else(|| sanitize_playbook_id(stem))
            .unwrap_or_else(|| "custom-playbook".to_owned());
        let first_heading = body
            .lines()
            .find_map(|l| l.trim().strip_prefix("# ").map(str::trim))
            .filter(|s| !s.is_empty());
        let title = fm
            .get("title")
            .and_then(|v| v.as_str())
            .map(str::to_owned)
            .or_else(|| first_heading.map(str::to_owned))
            .unwrap_or_else(|| stem.to_owned());
        let category = fm
            .get("category")
            .and_then(|v| v.as_str())
            .filter(|c| matches!(*c, "review" | "visual" | "cleanup" | "workflow"))
            .unwrap_or("review")
            .to_owned();
        let description = fm
            .get("description")
            .and_then(|v| v.as_str())
            .map(str::to_owned)
            .unwrap_or_else(|| "用户/社区自定义审查与工程规范剧本".to_owned());
        let tags: Vec<String> = fm
            .get("tags")
            .and_then(|v| v.as_str())
            .map(|raw_tags| {
                raw_tags
                    .trim_matches(|c| c == '[' || c == ']')
                    .split(',')
                    .map(|s| s.trim().trim_matches('"').trim_matches('\'').to_owned())
                    .filter(|s| !s.is_empty())
                    .take(8)
                    .collect()
            })
            .unwrap_or_default();
        let author = fm.get("author").and_then(|v| v.as_str()).map(str::to_owned);
        let source_url = fm
            .get("source_url")
            .or_else(|| fm.get("sourceurl"))
            .or_else(|| fm.get("source"))
            .and_then(|v| v.as_str())
            .map(str::to_owned);

        let entry = PlaybookEntry {
            mcp_uri: format!("helm://playbooks/{id}"),
            id: id.clone(),
            title,
            category,
            description,
            builtin: false,
            tags,
            author,
            source_url,
            file_path: Some(project_workspace::display_path(&path)),
            content: body,
        };
        if let Some(slot) = out.iter_mut().find(|p| p.id == id) {
            *slot = entry;
        } else {
            out.push(entry);
        }
    }
}

pub fn list_playbooks(data_root: &Path, project_root: Option<&Path>) -> Vec<PlaybookEntry> {
    let mut out = builtin_playbooks();
    load_playbooks_from_dir(&user_playbooks_dir(data_root), &mut out);
    if let Some(root) = project_root {
        load_playbooks_from_dir(&root.join(".helm").join(PLAYBOOKS_DIR_NAME), &mut out);
    }
    out
}

pub fn get_playbook(data_root: &Path, project_root: Option<&Path>, id: &str) -> Option<PlaybookEntry> {
    list_playbooks(data_root, project_root)
        .into_iter()
        .find(|p| p.id == id)
}

fn is_sensitive_filename(path: &Path) -> bool {
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if name.starts_with('.') {
        return true;
    }
    let blocked_tokens = [
        "auth",
        "credential",
        "secret",
        "token",
        "passwd",
        "password",
        "id_rsa",
        "id_ed25519",
        "private_key",
        "keystore",
        "claude.json",
    ];
    blocked_tokens.iter().any(|tok| name.contains(tok))
}

pub fn import_playbook_file(data_root: &Path, source_file: &Path) -> Result<PlaybookEntry, String> {
    let ext_ok = source_file
        .extension()
        .and_then(|s| s.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("md"));
    if !ext_ok {
        return Err("PLAYBOOK_MUST_BE_MARKDOWN".to_owned());
    }
    if is_sensitive_filename(source_file) {
        return Err("PLAYBOOK_SOURCE_FORBIDDEN".to_owned());
    }
    let meta = fs::symlink_metadata(source_file).map_err(|_| "PLAYBOOK_SOURCE_NOT_FOUND".to_owned())?;
    if meta.file_type().is_symlink() || !meta.is_file() || meta.len() > 256 * 1024 {
        return Err("PLAYBOOK_SOURCE_INVALID".to_owned());
    }
    let raw = fs::read_to_string(source_file).map_err(|_| "PLAYBOOK_READ_FAILED".to_owned())?;
    let stem = source_file
        .file_stem()
        .and_then(|s| s.to_str())
        .and_then(sanitize_playbook_id)
        .ok_or_else(|| "PLAYBOOK_ID_INVALID".to_owned())?;
    let dir = user_playbooks_dir(data_root);
    fs::create_dir_all(&dir).map_err(|_| "PLAYBOOK_DIR_FAILED".to_owned())?;
    let dest = dir.join(format!("{stem}.md"));
    crate::store_io::write_bytes_atomic(&dest, raw.as_bytes())
        .map_err(|_| "PLAYBOOK_WRITE_FAILED".to_owned())?;
    let mut loaded = Vec::new();
    load_playbooks_from_dir(&dir, &mut loaded);
    loaded
        .into_iter()
        .find(|p| p.file_path.as_deref() == Some(project_workspace::display_path(&dest).as_str()))
        .ok_or_else(|| "PLAYBOOK_LOAD_FAILED".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn loads_builtin_and_hot_reloads_custom_community_playbook() {
        let dir = tempdir().unwrap();
        let initial = list_playbooks(dir.path(), None);
        assert!(initial.len() >= 6);
        assert!(initial.iter().any(|p| p.id == "review-frontend-visual"));

        let src = dir.path().join("x-motion-guide.md");
        fs::write(
            &src,
            "---\nid: x-motion-guide\ntitle: 社区动效精修清单\ncategory: visual\ntags: [motion, hover]\nsource_url: https://github.com/example/guide\n---\n# 社区动效\n检查 120Hz 帧率稳定性。\n",
        )
        .unwrap();
        let imported = import_playbook_file(dir.path(), &src).unwrap();
        assert_eq!(imported.id, "x-motion-guide");
        assert_eq!(imported.category, "visual");
        assert!(!imported.builtin);
        let all = list_playbooks(dir.path(), None);
        assert!(all.iter().any(|p| p.id == "x-motion-guide" && p.mcp_uri == "helm://playbooks/x-motion-guide"));

        // Non-markdown, sensitive filenames, and Windows reserved stems must be rejected.
        let env_file = dir.path().join(".env");
        fs::write(&env_file, "SECRET=1").unwrap();
        assert_eq!(import_playbook_file(dir.path(), &env_file).unwrap_err(), "PLAYBOOK_MUST_BE_MARKDOWN");

        let secret_md = dir.path().join("auth-credentials.md");
        fs::write(&secret_md, "token=abc").unwrap();
        assert_eq!(import_playbook_file(dir.path(), &secret_md).unwrap_err(), "PLAYBOOK_SOURCE_FORBIDDEN");

        assert!(sanitize_playbook_id("nul").is_none());
        assert!(sanitize_playbook_id("CON").is_none());
    }
}
