# ArtCraft Acme Phase 1 交接

## 完成項目

- `artcraft_acme` 是 Rust 桌面程式，以 AcmeUI-Native `9f5254a` 的元件樹、版面配置和 wgpu renderer 呈現。視窗有原版風格的自訂標題列、分組側欄、麵包屑和歷史紀錄工具列。Home、Library 和其他工具可從側欄切換。Library、登入和桌面工具的可用範圍在介面上有明確提示。
- Image、Video、Audio 共用 prompt editor、model picker 和 Generate。Image、Video 可選比例、解析度和數量。Audio 可選格式、取樣率和數量。三頁各自保留工作階段草稿。`src/view_model.rs` 定義 `CreationViewModel`，`src/mock.rs` 提供目錄和模擬結果。
- 共用控制項、圖示和可關閉的 toast 採用原版近黑色階、white/15 細線、3 px 控制項圓角、品牌藍及工作區既有的 Archivo、Inter、Geist Mono。實際鍵盤焦點、選單選取狀態和多行文字的值與選取範圍由 AccessKit 發布到 Windows UI Automation。
- AcmeUI 的固定版本缺少視窗層的 AccessKit 接線及載入內嵌字型的 API。本階段以 `src/window.rs` 的 winit host 掛上 AccessKit adapter，並透過 AcmeUI 同樣使用的 Cosmic Text 註冊字型。視窗初始大小依主螢幕與 DPI 調整。960×640 邏輯像素下，開啟選單時空白狀態提示縮成一行，保留所有編輯器控制項。

## 執行

從 ArtCraft workspace 根目錄執行 `cargo run -p artcraft_acme`。Tab 和 Shift+Tab 巡覽控制項，Enter 或 Space 啟動，選單可用方向鍵選取及 Escape 關閉。Prompt 中的 Enter 換行，Ctrl+Enter 執行模擬產生。

```powershell
$env:ARTCRAFT_PAGE = 'create-image'
$env:ARTCRAFT_SCREENSHOT = Join-Path (Get-Location) 'artcraft-acme\image.png'
$env:ARTCRAFT_SCREENSHOT_EXIT = '1'
cargo run -p artcraft_acme
Remove-Item Env:ARTCRAFT_PAGE, Env:ARTCRAFT_SCREENSHOT, Env:ARTCRAFT_SCREENSHOT_EXIT
```

三個環境變數一起使用會以 AcmeUI 的 CPU renderer 輸出 1440×900 PNG 後結束。省略 `ARTCRAFT_SCREENSHOT_EXIT` 時，視窗照常執行並將第一張呈現的 Scene 另存為 PNG。完整頁面代號見 [README.md](README.md)。

## artcraft_core 整合需求

1. **模型與參數。** 以 `Backend::load_models(Modality)` 和 `Event::Models` 更新 `models::Catalog`，把 `image_page`、`video_page`、`audio_page` 的 `ModelInfo` 轉成 `CreationViewModel::choices`。使用核心的穩定模型 ID、預設值、支援的輸出參數和批次限制。替換模型或目錄時重新檢查草稿選項。
2. **產生與成本。** 將草稿轉為 `Backend::estimate_cost` 與 `Backend::generate` 所需的欄位及 `EnqueueMeta`。以 `Event::Cost`、`Event::Enqueued`、`Event::EnqueueFailed` 更新成本、工作狀態與錯誤。現有 trait 的 `generate` 回傳即時 UI 狀態文字，真正入列結果由 backend 事件帶回。
3. **喚醒與資料。** `Backend::new` 需要 `repaint::RepaintHandle`。可讓 `Repaint` 實作以 winit proxy 傳回 backend 喚醒事件，和 AccessKit 事件一起進入 host，由 UI 執行緒呼叫 `Backend::drain`。登入、credits 和 Library 接續使用 `Event::Session`、`Event::Credits`、`feed::FeedStore` 與工作、媒體事件。
4. **Workspace。** 根 `Cargo.toml` 已註冊成員。隔離驗證副本的 `scratch/workspace/Cargo.lock` 在核對時比根 lockfile 多三筆依賴關係。兩筆來自 `artcraft_acme` 的 `acme-text` 與 `unicode-segmentation`，另一筆是 `artcraft_native` 對 `artcraft_core` 的依賴。請在整合根工作區時一併更新 lockfile。

## 驗證結果

Windows 11、150% DPI、RTX 3060、Rust/Cargo 1.99.0 `x86_64-pc-windows-gnu`。Cargo 命令在 `artcraft-acme/scratch/workspace` 的 workspace 副本執行，使用根 manifest 及核心的當時版本。Cargo 同時列出既有其他 crate manifest 的警告。

| 檢查 | 結果 | 證據 |
| --- | --- | --- |
| `cargo build -p artcraft_acme` | PASS | 退出碼 0，dev profile 6.37 s。[記錄](scratch/final-build.log) |
| `cargo test -p artcraft_acme` | PASS | 退出碼 0，4 passed、0 failed。涵蓋草稿隔離、鍵盤選單、Unicode 多行與選取範圍，以及最小尺寸選單與 toast 控制項邊界。[記錄](scratch/final-test.log) |
| `cargo clippy -p artcraft_acme --all-targets -- -D warnings` | PASS | 退出碼 0，`artcraft_acme` lint 無警告。[記錄](scratch/final-clippy.log) |
| `cargo check -p artcraft_acme --all-targets` 與兩格縮排 rustfmt 檢查 | PASS | 退出碼 0。[Cargo 記錄](scratch/final-check.log) |
| PNG 診斷 | PASS | 六張 1440×900 離屏 PNG，實際視窗的首張 Scene 為 1848×1008。無效頁面和無法寫入的路徑皆回傳 1。[Image](scratch/create-image.png) · [Video](scratch/create-video.png) · [Audio](scratch/create-audio.png) · [Home](scratch/home.png) · [Library](scratch/library.png) · [工具頁](scratch/remove-background.png) · [實際視窗 Scene](scratch/live-presented.png) |
| Windows wgpu 視窗及 UI Automation | PASS | 多行輸入、選單方向鍵與選取、Escape 後焦點返回、切頁、側欄、模擬產生、標題列拖移、最小化、最大化、還原與關閉。UIA TextPattern 讀回兩行完全相符並報告一個 caret range。[最小視窗實際畫面](scratch/min-picker.png) · [同一狀態的 UIA 樹](scratch/min-picker-uia.txt) |
| 獨立程式與視覺審查 | PASS | 審查涵蓋文字資料及焦點邊界。視覺獨立評分 94/100，六個維度皆達 4/5，觀察範圍內無重大缺陷。 |
| 原生 dev 效能取樣 | PASS | 960×640 邏輯像素，連續六個同頁 focus/輸入畫面為 5.66–10.86 ms。切換畫面結構的單次樣本中，顯示 toast 為 137.56 ms、開啟選單為 117.58 ms。數據為應用程式從建 Scene 到 renderer 回傳的時間。[記錄](scratch/live-acceptance.log) |
| 實體螢幕閱讀器、注音 IME、200% 縮放、macOS/Linux 和 release 效能 | NOT_RUN | 驗證範圍為 Windows 150% dev build。TextPattern 提供邏輯行和選取範圍，逐字放大定位仍待驗證。 |

視覺分項為構圖 5、排版 4、色彩與對比 5、間距與細節 5、互動回饋 4、原版識別 5。檢查實際 PNG 後修正加權字型回退、Home 卡片換行和窄視窗裁切；小尺寸 HUD 較密，切換畫面結構仍比同頁輸入慢。

Phase 1 的程式提交為 `2ba2017` 與 `2c79155`，位於本機 `feat/acmeui-native`。測試用視窗已正常關閉。過程中一次 nightly 診斷觸發 rustup 自動安裝 GNU nightly；建置與驗收使用原有的 stable 1.99。
