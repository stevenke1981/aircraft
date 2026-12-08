# ArtCraft Acme Phase 2 交接

## 交付內容

- `18201c6` 新增 `artcraft_core` 目錄轉接與工作區狀態。以核心的模型選項組成 Image、Video、Audio 的估價與生成請求，透過請求鍵忽略過期報價。工作輪詢使用 `FeedStore`，並保留早於送出回覆就完成的工作。
- `f931f1c` 接上 AcmeUI 桌面。winit 的 `EventLoopProxy` 喚醒主執行緒，由主執行緒逐幀 drain 核心事件。沿用核心的既有登入匯入，支援瀏覽器裝置碼與帳密。標題列顯示使用者與點數，登出狀態也能編輯草稿和選模型。
- 生成頁顯示報價、排隊、失敗和完成狀態。`MediaCache` 在背景解碼，主執行緒將 RGBA 交給 AcmeUI。Library 分頁共用卡片，燈箱可巡覽已載入的項目、複製 prompt、選擇原始檔下載位置及確認刪除。
- 視窗會標示不可用的播放、缺少參考檔的模型與服務錯誤。`ARTCRAFT_MOCK=1` 提供本機樣本與模擬生成。瀏覽器核准可以在關閉登入對話框後繼續。

Phase 1 的交付紀錄保存在 `4c89542`，Phase 2 以 `fd4e878` 的核心 API 為基礎。

## 執行方式

在 workspace 根目錄執行以下指令。其他畫面代號與 PNG 診斷方式見 [README.md](README.md)。

```powershell
$env:LIBCLANG_PATH = 'C:/Program Files/LLVM/bin'
$env:SQLX_OFFLINE = 'true'
cargo run -p artcraft_acme
```

如需離線操作，先設定 `$env:ARTCRAFT_MOCK = '1'`。若要使用正式後端，請在啟動前移除該環境變數。

## 驗證

- `PASS` `cargo build -p artcraft_acme`。[final-build.log](target/phase2-qa/final-build.log)
- `PASS` `cargo test -p artcraft_acme`，15 項通過。[final-tests.log](target/phase2-qa/final-tests.log)
- `PASS` `cargo test -p artcraft_core backend::media_cache::tests`，8 項通過。[core-media-tests.log](target/phase2-qa/core-media-tests.log)
- `PASS` `cargo clippy -p artcraft_acme --all-targets --no-deps -- -D warnings`。[final-target-clippy.log](target/phase2-qa/final-target-clippy.log)
- `FAIL` `cargo clippy -p artcraft_acme`。工作區既有的 `enums` 依賴觸發 `clippy::deprecated_semver`。[final-clippy.log](target/phase2-qa/final-clippy.log)
- `PASS` Windows 原生互動與獨立視覺審查。檢查 960×640 邏輯像素、150% DPI 的視窗，以及 1440×900 PNG。獨立評分 93/100，六項皆達 4/5，抽查無重大缺陷。
- `NOT_RUN` 正式帳戶與遠端操作。登入、計價、付費生成及私人檔案下載或刪除的介面接線，採用核心事件測試和 mock 操作驗證。
- `BLOCKED` `artcraft-acme/scratch/` 清理。清點 7,774 個檔案，共 5,104,676,394 bytes，無 Git 追蹤檔或重解析點。執行政策以 `blocked by policy` 拒絕 PowerShell 遞迴刪除，目錄仍在。

在 Windows x64 與 Rust 1.99 驗證。原生互動涵蓋編輯草稿、選單鍵盤焦點、登入遮罩、Library 換頁、燈箱巡覽與模擬刪除。UI Automation 確認密碼欄沒有值，換頁後焦點落在新頁第一張卡。Windows 的 ComboBox 可取得焦點並用鍵盤開啟，工具未偵測到 ExpandCollapsePattern。

本機 RTX 3060 的 dev build，在最終 mock 視窗樣本中，首幀耗時 186.74 ms。其後 17 個已呈現畫面的總耗時中位數為 9.69 ms，p95 為 127.71 ms。此量測涵蓋場景建構及 render 呼叫，樣本包含切換頁面和對話框。[windows-final-frames.log](target/phase2-qa/windows-final-frames.log)

獨立審查依序評為構圖 5/5、可讀性 5/5、色彩與影像 4/5、間距 4/5、互動 5/5、視覺一致性 5/5。模擬地景在燈箱放大時可見像素邊緣，Library 末頁的返回按鈕距離左側卡片較遠。下列畫面與記錄留在本機忽略的 `target/phase2-qa/`。

- Windows 的生成頁、選單與 Library 換頁。[生成歷史](target/phase2-qa/windows-min-feed.png)、[鍵盤選單](target/phase2-qa/windows-min-picker.png)、[Library 第二頁](target/phase2-qa/windows-min-library-page2.png)
- 登入、燈箱與刪除確認。[登入](target/phase2-qa/windows-min-sign-in.png)、[燈箱](target/phase2-qa/windows-min-lightbox.png)、[刪除確認](target/phase2-qa/windows-min-delete.png)
- 1440×900 CPU 截圖。[Library](target/phase2-qa/final-library.png)、[Audio](target/phase2-qa/final-create-audio.png)、[Video](target/phase2-qa/final-create-video.png)

## 核心與工作區交接

- 原始 Clippy 指令的阻擋點是 `crates/schema/public/enums/src/by_table/users/user_signup_source.rs:21`。`#[deprecated(since = "2026-01-30")]` 在 `fd4e878` 已存在。套件本身的嚴格 lint 已通過。
- `Backend::poll_jobs`、`load_batch`、`load_prompt` 的錯誤目前只記錄到核心 log，介面以等待期限呈現失敗。若要立即顯示伺服器原因，可在核心提供具型別的失敗事件，連同輪詢或檔案請求識別值回傳。
- 刪除與下載收到現有的成功事件或錯誤通知後解除進行狀態。若要把多筆操作各自追蹤，核心錯誤事件需帶上媒體 token 或目的路徑。
- 本地提交位於 `feat/acmeui-native`，未推送。此次測試開啟的 Windows 視窗均已正常關閉。

## Phase 3a · 伺服器工具

- 接通 Remove Background（ArtCraft、已連接的 fal BYO）、Background Change（Beeble SwitchX）、Image Angles、3D Object 與 ArtCraft 託管的 World Labs 3D World。需要估價的工具在按鈕顯示核心回傳點數。工具依工作 token 輪詢並顯示進度、錯誤及結果。Library 可辨識、開啟與下載 3D 檔案。
- 新增獨立的核心工具事件與具識別值的失敗事件。既有 native 繼續使用原本的事件型別與錯誤行為。
- 兩個 Watermark Remover 均有可到達的頁面。原版僅模擬成功，repo 沒有送件、計價或取結果的契約，桌面明示服務不可用。Beeble 於正式伺服器的可用性仍需實際帳戶驗證。World 使用現行桌面已啟用的 ArtCraft 託管路徑。
- `PASS` 三套件建置、測試與 `clippy --all-targets --no-deps`。Acme 19、core 47、native 28 項測試通過，native 原有 1 項忽略。[建置](target/phase3-qa/3a-build.log)、[測試](target/phase3-qa/3a-tests.log)、[Clippy](target/phase3-qa/3a-clippy.log)
- `PASS` 獨立視覺 90/100，六項均達 4/5。Windows 960×640 邏輯像素、150% DPI 以 Enter 切換角度後焦點留在同一個設定鍵。最小視窗顯示最近兩筆工作，大畫面可見縮圖與三種樣本狀態。四個暖畫面樣本的 p95 為 307.32 ms，包含調整視窗尺寸，僅供後續量測比較。[Windows](target/phase3-qa/3a-windows-min.png)、[樣本狀態](target/phase3-qa/3a-image-angles.png)、[工具索引](target/phase3-qa/3a-tools.png)
- `NOT_RUN` 正式登入、付費工具與遠端檔案操作。Phase 2 的 scratch 目錄已由使用者清理。

## Phase 3b · 本機影音工具

- Frame Extractor 可定位影片、設定影格數與間隔、瀏覽縮圖，並把播放頭所在影格存成原尺寸 PNG。Video Editor 可加入多段素材、設定入點與出點、分割、排序、刪除、復原和重做，並匯出 H.264／AAC MP4。含混合音訊來源時，無聲片段補上靜音。兩頁的播放預覽均為無聲取樣。剪輯採單軌，未移植網頁編輯器的多軌、動畫和特效。
- 需在 `PATH` 上提供 `ffmpeg` 和 `ffprobe`。Windows 原生驗證確認缺少工具時有明確錯誤，AccessKit 可讀取文字。一般關窗會等待本機工序結束後退出。[缺少 FFmpeg](target/phase3-qa/3b-windows-no-ffmpeg.png)
- `PASS` FFmpeg 9.1 本機測試工具 7 項。實測極短裁切僅輸出一個影格，並涵蓋截點前 1 ms、截點、片尾、時間戳偏移的來源與無聲片段。預覽及 PNG 選取當時顯示的影格。
- `PASS` Windows 960×640、150% DPI 以兩段本機素材驗證。擷取 10 張影格並存出 320×180 PNG。影片經分割、調序、裁切與鍵盤復原／重做後，匯出 5.000 秒 H.264／AAC MP4，最後兩秒為靜音。獨立視覺 94/100，六項均至少 4/5。最小視窗同時顯示兩張擷取縮圖，其餘以按鈕巡覽。[擷取](target/phase3-qa/3b-windows-frames.png)、[剪輯](target/phase3-qa/3b-windows-editor.png)
- `PASS` 三套件建置、測試及 `clippy --all-targets --no-deps`。Acme 25、core 47、native 28 項測試通過，native 原有 1 項忽略。核心及 native 的既有 Clippy 警告仍會列出。[建置](target/phase3-qa/3b-build.log)、[測試](target/phase3-qa/3b-tests.log)、[Clippy](target/phase3-qa/3b-clippy.log)
- 在 320×180、24 fps 素材上，8 次獨立取樣的 FFmpeg 子程序中位數為 49.11 ms，包含啟動、定位、解碼和 PNG 編碼。修正選幀的補充實測約 45–50 ms。未量測 4K、HDR 或長片的效能。

## Phase 3c · Draw 與 Edit Image

- 從 Tools 開啟 Draw，或從側欄開啟 Edit Image。兩頁共用自繪 AcmeUI 畫布與 CPU raster。支援筆刷、橡皮擦、加減遮罩、六層圖層、顯示切換、重排、復原與重做。方向鍵移動畫筆，Space 或 Enter 落筆。匯入保留長寬比與 EXIF 方向，畫布長邊上限 1600 px。PNG 輸出合成可見圖層，遮罩只作為預覽和局部重繪的輸入。
- 提示詞編修用 Nano Banana 的既有 ArtCraft OmniGen 路徑。局部重繪用 Flux Pro 1 Fill，送出同尺寸的黑白遮罩。核心沿用既有 `image` 依賴及工具工作事件，並將完成的媒體帶入 Library。底圖與遮罩均以上傳中間檔處理。
- `PASS` Windows 960×640、150% DPI 驗證匯入帶 EXIF 旋轉的 JPEG、畫筆拖曳、橡皮擦、切換圖層可見性、鍵盤復原／重做、遮罩、提示詞輸入及 PNG 儲存與重開。實際匯出為 960×640 RGBA，未帶入遮罩。修正後確認拖曳前後畫布的可操作區域位置與大小相同。交接圖使用本機程式產生的測試素材。[Draw](target/phase3-qa/3c-draw-windows.png)、[Edit Image](target/phase3-qa/3c-final-windows.png)、[1440×900](target/phase3-qa/3c-edit-1440.png)、[匯出 PNG](target/phase3-qa/3c-gui-canvas.png)
- `PASS` 獨立視覺 91/100，六項均至少 4/5。最小視窗的尺寸與模型標示較小，Draw 以麵包屑和頁名標示位置。AccessKit 可操作畫布，未提供像素座標播報。Windows 174 筆暖畫面的繪製呼叫中位數為 8.57 ms，混合操作 p95 為 79.39 ms，場景處理中位數為 3.01 ms。未量測 GPU 完成時間或滿尺寸六層負載。[原生記錄](target/phase3-qa/3c-windows.log)
- `PASS` 三套件建置、測試及 `clippy --all-targets --no-deps`。Acme 32、core 50、native 28 項測試通過，native 原有 1 項忽略。測試涵蓋遮罩的尺寸與極性、請求欄位、工作結果進入 Library，以及出界再返回不會留下多餘筆畫。[建置](target/phase3-qa/3c-build.log)、[測試](target/phase3-qa/3c-tests.log)、[Clippy](target/phase3-qa/3c-clippy.log)
- `NOT_RUN` 付費生成與螢幕閱讀器實際朗讀。雲端契約以離線測試驗證，mock 會停用送件並顯示原因。

## Phase 3d · 3D Stage 移植計畫

- [3D_STAGE_PLAN.md](docs/3D_STAGE_PLAN.md) 盤點共用 Three.js 引擎的場景圖、gizmo、角色姿勢、相機、kitbash 素材與 PNG 擷取。文件提出 Rust 場景資料、wgpu 視窗、資產快取、姿勢和離線輸出的邊界，以及可逐步驗收的里程碑。README 加入文件入口。
- `PASS` 原生視窗確認側欄保留 **SOON**，**Open in web app** 在 AccessKit 中是可操作的連結。目標路由為 `https://app.getartcraft.com/pagescene`。本步提交為文件變更。[Windows](target/phase3-qa/3d-stage-windows.png)、[1440×900](target/phase3-qa/3d-stage-1440.png)
- `PASS` 獨立審查核對現行引擎分工及各里程碑，並確認 Stage 的網頁連結位於占位頁內。
- `PASS` 三套件建置、測試及 `clippy --all-targets --no-deps`。Acme 32、core 50、native 28 項通過，native 原有 1 項忽略。計畫及 README 的 25 個相對連結均可解析。效能數字是後續移植的驗收目標。[建置](target/phase3-qa/3d-build.log)、[測試](target/phase3-qa/3d-tests.log)、[Clippy](target/phase3-qa/3d-clippy.log)
- Phase 3 四步均保留在本機 `feat/acmeui-native`，QA 成果位於忽略的 `target/phase3-qa/`。

## Phase 4 · 3D Stage 里程碑 1

- 新增無 UI 的 `artcraft_stage` workspace crate。原生 `StageDocument` 使用版本 1，保存穩定 ID、父子關係、局部變換、可見性、鎖定、材質、資產參照與渲染相機。座標沿用 Three.js 的右手系、Y 軸朝上及 XYZ 歐拉角弧度。文件驗證會拒絕循環、缺少父節點、重複 ID 及非有限變換。[crate 說明](../crates/desktop/artcraft_stage/README.md)
- `SceneEditor` 提供可復原及重做的指令。選取、視窗相機、工具和拖曳預覽屬於工作階段。一次有效的拖曳只產生一筆復原紀錄，取消或沒有變更時保留既有歷史。
- Web 相容層讀取現行與舊版 `SaveManager` 格式，保留原始 JSON、天空盒、時間軸及未辨識的物件和相機。Web 匯出可改寫能保真的欄位。階層、清單結構或動畫控制的名稱與變換等超出目前可保真範圍時，以名稱、ID 或 JSON 路徑回報，並可保存原生文件。兩份合成測試場景附有產生器與來源紀錄。[測試場景](../crates/desktop/artcraft_stage/tests/fixtures/README.md)
- `PASS` Windows x64、Rust 1.99。四套件通過 `--locked --offline` 建置、測試與 `clippy --all-targets --no-deps`。Stage 22 項（8 單元、14 整合），Acme 32 項，core 50 項，native 28 項通過，native 另有 1 項原已忽略。新 crate 另通過 `-D warnings`。Core 與 native 仍列出既有的 `chunks_exact` 警告。格式檢查、測試資料重建檢查及 15 個文件來源連結也通過。[建置](target/phase4-qa/build.log)、[測試](target/phase4-qa/tests.log)、[Clippy](target/phase4-qa/clippy.log)、[Stage 嚴格 Clippy](target/phase4-qa/stage-strict-clippy.log)
- `PASS` 獨立審查核對 XYZ 順序、文件邊界、拖曳歷史、相機選擇與 Web 時間軸相容性。實作保留無法解析的相機與物件，也明確拒絕匯出 Web 重開後會被關鍵影格或動畫片段覆蓋的編輯。
- release 基準於 Ryzen 9 3900X 各量測 15 次。10,000 節點的原生文件載入中位數 13.304 ms，沿整條父子鏈換算座標 0.555 ms。2,000 節點的 Web 場景載入 17.407 ms，變換後匯出 20.059 ms。單次手勢內的 10,000 次預覽更新為 0.141 ms。量測涵蓋本機合成資料，不含資產載入、渲染與檔案 I/O。[效能記錄](target/phase4-qa/performance.log)
- `N/A` 視窗與渲染驗收。本步交付文件模型與相容層，3D Stage 側欄保留 **SOON** 及網頁入口。

## Phase 5 · 3D Stage 里程碑 2

- **3D Stage** 現可直接編輯原生 `StageDocument`。初始場景的方塊、球體、圓柱和平面均由 Rust 產生網格。視窗繪製光照、深度測試格線、可見輪廓與 gizmo，頁面也保留指向 `/pagescene` 的 **Open in web app** 連結。[操作說明](README.md)
- 視窗射線與 gizmo 命中共用投影和邏輯座標。Outliner 與視窗共用選取。移動、旋轉、縮放可切換世界／本地軸與格點吸附。拖曳預覽由 `SceneEditor` 於放開時合併成一筆變換指令。數值欄與鍵盤微調也使用同一指令。隱藏物件從選取測試排除，鎖定物件仍可檢視。帶旋轉物件的 World Scale 以選取世界軸在本地軸上的投影權重調整比例，介面會說明此近似。
- `PASS` Windows x64、Rust 1.99。四套件通過 `--locked --offline` 建置、測試及 `clippy --all-targets --no-deps`。Stage 27 項（8 單元、19 整合）、Acme 33 項、core 50 項、native 28 項通過，native 有 1 項既有忽略。Stage 與 Acme 無新增 Clippy 警告，core 與 native 仍列既有的 `chunks_exact` 警告。[建置](target/phase5-qa/build.log) · [測試](target/phase5-qa/tests.log) · [Clippy](target/phase5-qa/clippy.log)
- `PASS` Windows 原生視窗在 960×640 邏輯像素與 150% DPI 驗證三種 gizmo 拖曳、單步復原、鍵盤微調、數值輸入與 UIA SetValue。也驗證滑鼠與鍵盤新增／刪除、隱藏後的射線排除、鎖定後拒絕變換、Outliner 選取、世界／本地軸、吸附切換、orbit、pan、zoom，以及將選取物件置中取景。切到 Image 再回 Stage 後，兩張原生截圖的 SHA-256 一致，復原及重做仍能切換先前的旋轉值。測試視窗已關閉。[原生互動紀錄](target/phase5-qa/native-ui.json) · [切頁前](target/phase5-qa/stage-live-before-page.png) · [切頁後](target/phase5-qa/stage-live-after-page.png)
- `PASS` 已檢視 960×640、1440×900 及最小窗 150% 的實際渲染。首輪檢查發現最小窗 Inspector 底部超界與球體被遮擋。改成最小窗雙欄 Outliner、調整球體位置及淡化格線後，Inspector 落在邏輯座標 y319–582，側欄 Sign in 落在 y584–624。獨立視覺審查 90/100，構圖 5、文字 4、色彩 4、間距 5、互動 4、風格與用途 5，無重大缺陷。小尺寸的快捷提示字偏小，Outliner 偶爾縮略狀態文字，Inspector 保留完整狀態。[960×640](target/phase5-qa/stage-960x640.png) · [1440×900](target/phase5-qa/stage-1440x900.png) · [最小窗 150%](target/phase5-qa/stage-960x640-dpi150.png)
- `PASS` AccessKit dump 確認 `3D viewport` 為可聚焦 Canvas，Outliner 提供 ListBox 和選取狀態，Inspector 的九個欄位有名稱及 SetValue，旋轉含度數單位。原生 Windows UIA 實測對應的選取、焦點與數值操作。[AccessKit 960×640](target/phase5-qa/stage-960x640.json) · [AccessKit 1440×900](target/phase5-qa/stage-1440x900.json) · [AccessKit 150%](target/phase5-qa/stage-960x640-dpi150.json)

### 非同步讀回與量測

AcmeUI `9f5254a` 的 device／queue 為 renderer 私有欄位，公開影像介面接收 RGBA8。Stage 使用同版 wgpu `29.0.4` 的獨立裝置離屏渲染。背景執行緒重用 staging buffer，以 `map_async` 讀回，fence 等待上限 2 秒。主執行緒最多保留一筆待完成的請求，合併後續變更，長邊上限 1536 實體像素。Acme 以同一 `ImageKey` 更新貼圖。裝置或讀回失敗會在 Stage 顯示原因與重試控制。Workspace lockfile 只增加新依賴與對既有版本的引用。

在 Ryzen 9 3900X、RTX 3060、Vulkan 4× MSAA 的 Windows dev build，以四個圖元在最小窗 150% DPI 持續轉動 10 秒，輸入路徑含 165 點。Stage 目標為 642×576 實體像素。以下為暖機後樣本，以毫秒計。[量測資料](target/phase5-qa/acceptance.json) · [原生事件與畫面時間](target/phase5-qa/live-stage.log)

| 量測區段                          | 樣本 |    p50 |    p95 |
| --------------------------------- | ---: | -----: | -----: |
| GPU 提交至解除映射（含繪製與複製） |  644 |  2.319 |  3.815 |
| Worker 整幀                       |  644 |  3.910 |  5.563 |
| 送出 worker 請求到 UI 取得像素     |  644 | 14.270 | 16.037 |
| 建立 Acme RGBA8 影像物件           |  644 |  0.330 |  0.404 |
| 原生視窗繪製與呈現呼叫             |  684 | 15.210 | 16.100 |

貼圖上傳包含在視窗呈現呼叫，尚無獨立上傳時間。開始到結束的程序 Private Bytes 增加 8.3 MiB，Working Set 增加 1.4 MiB。另以 1024×640、40 幀離屏測試核對列填充、遮擋、覆疊及改變尺寸，Vulkan／DX12 提交至解除映射 p95 為 2.24／1.58 ms。[Vulkan](target/phase5-qa/gpu/smoke.log) · [DX12](target/phase5-qa/gpu/dx12/smoke.log)

`NOT_RUN` 實際螢幕閱讀器朗讀、其他 GPU／作業系統與後續里程碑的大型 GLB 場景。

本機實作提交為 `7aebc86`、`fdc12d3`、`46e03a3`。驗收檔案在忽略的 `artcraft-acme/target/phase5-qa/`。

## Phase 6 · 3D Stage 里程碑 3

- `PASS` **Import GLB** 使用原生檔案選擇器。拖入 viewport 時，射線優先命中可見模型的幾何表面，否則落在地面。資產以 glTF 公尺和 +Y up 匯入，落點是模型原點。實測地面落點為 `(1.285, 0, −0.690)`，模型表面落點為 `(−0.055, 1.540, −0.136)`。原生 **Save project** 另存後，以 **Open project** 重開並選取相同物件，Inspector 顯示同一組位置。[操作紀錄](target/phase6-qa/native-ui.json) · [另存檔](target/phase6-qa/native-roundtrip.stage.json)
- `PASS` GLB 後台解碼支援靜態三角網格、內嵌 PNG/JPEG，以及 base color、metallic-roughness、normal 貼圖。共用的解碼快取及 GPU 快取各有 192 MiB 上限，GPU 另限 128 個資產及每幀 100 萬個可見 GLB 三角形。限制包括 GLB 64 MiB、JSON 4 MiB、每資產 25 萬個三角形和 75 萬個頂點、貼圖長邊 4096、內嵌貼圖解碼後總計 64 MiB。亦限制階層、accessor、壓縮貼圖和稀疏資料的工作量。惡意或無效輸入測試涵蓋截斷、越界、超限及不支援的格式。快取命中會立即回報「已新增」。[解碼限制](../crates/desktop/artcraft_stage/src/asset.rs) · [授權與依賴用途](ATTRIBUTION.md)
- `PASS` 素材請求比對場景世代、物件 ID、來源與請求序號。替換場景、刪除或復原同一 ID 後，過期結果會在加入快取前捨棄。原生專案以分離的背景工作讀寫，保存穩定 ID、材質、變形、場景資料及資產參照。存檔透過同目錄暫存檔原子替換。相對路徑以專案目錄解析，另存至其他目錄時，存檔快照會將原相對參照轉為絕對路徑，保留指向的檔案。[專案測試](../crates/desktop/artcraft_stage/tests/it/project.rs) · [快取測試](src/stage/assets/tests.rs)
- `PASS` 檔案缺失、格式不支援與載入失敗在 Outliner 提供原因及 **Retry**。原生 UIA 確認可從物件列按 Tab 聚焦 Retry，還原檔案後按 Enter 會重載並將焦點移回物件列。AccessKit 提供 ListBox、已選狀態、可聚焦按鈕和錯誤即時區域。載入 Workshop 期間以鍵盤和滑鼠各切換一次 Snap，切換生效時 Outliner 仍顯示模型正在載入。[重試完成](target/phase6-qa/retry-restored.png) · [鍵盤](target/phase6-qa/native-ui.json) · [滑鼠](target/phase6-qa/native-pointer-loading.json)
- `PASS` 初次截圖重現了 1440×900 的 `Rotate` 字形缺筆。文字貼圖對齊實體像素後，兩個尺寸的標籤都已清楚。快捷提示改用 13 px，最小窗 Inspector 的角度單位完整可見。已檢視實際成像，獨立審查 **93/100**，構圖 4、文字 5、色彩 5、間距 4、互動 5、風格與用途 5。較長的物件列與 Inspector 標題會縮略，完整錯誤及輔助名稱仍可取得。無重大視覺缺陷。[初次截圖](target/phase6-qa/pylon-initial.png) · [材質 GLB](target/phase6-qa/pylon-1440x900.png) · [錯誤 960×640](target/phase6-qa/placeholder-960x640.png) · [最小窗 150%](target/phase6-qa/placeholder-960x640-dpi150.png) · [AccessKit](target/phase6-qa/placeholder-960x640-dpi150.json)
- `PASS` Windows x64、Rust 1.99。四套件通過 `cargo build --locked --offline`、`cargo test --locked --offline` 與 `cargo clippy --locked --offline --all-targets --no-deps`。Stage 37 項（8 單元、29 整合）、Acme 39 項、core 50 項、native 28 項通過，native 有 1 項既有忽略。Stage 與 Acme 無新增 Clippy 警告。Core 與 native 仍有既有的 `chunks_exact` 警告。Workspace `Cargo.lock` 的增量登錄了這兩個套件使用的新依賴與既有版本。[建置](target/phase6-qa/build.log) · [四套件測試](target/phase6-qa/tests.log) · [Acme 最終測試](target/phase6-qa/acme-final-tests.log) · [Clippy](target/phase6-qa/clippy.log) · [Acme 最終 Clippy](target/phase6-qa/acme-final-clippy.log)

### RTX 3060 原生環繞

Rust 程序生成的 Workshop 含 20 個可見 GLB 實例、234,240 個三角形與八張 1024×1024 貼圖。Windows dev build，Ryzen 9 3900X，RTX 3060 12 GB，驅動 610.88，Vulkan 4× MSAA。實體視窗為 1440×900，診斷渲染為 100%，作業系統螢幕縮放為 150%，內部 Stage 目標為 908×574。使用 165 點滑鼠右鍵路徑，取暖機後連續環繞的 10.003 秒，期間關閉 PNG 診斷。呈現時間取自應用程式成功呈現呼叫，Stage 內容更新則以影像版本對應下一次呈現。[場景](target/phase6-qa/workshop-1440x900.png) · [環繞後](target/phase6-qa/workshop-orbit-after.png) · [場景清單](target/phase6-qa/fixtures/manifest.json) · [原始紀錄](target/phase6-qa/workshop-live.log) · [量測統計](target/phase6-qa/workshop-measurement.json) · [再生方式](../crates/desktop/artcraft_stage/examples/PHASE6_FIXTURES.md)

| 量測項目                         | 樣本 | p50 (ms) | p95 (ms) |
| -------------------------------- | ---: | -------: | -------: |
| 視窗呈現間隔                     |  596 |   16.743 |   18.115 |
| 內容更新的 Stage 呈現間隔        |  533 |   16.823 |   32.380 |
| 視窗繪製與呈現呼叫               |  596 |   13.620 |   16.400 |
| Stage worker 整幀                |  534 |    4.778 |    8.631 |
| Stage 提交至解除映射，含繪製     |  534 |    2.844 |    6.342 |

`PASS` 兩種呈現間隔的 p95 均低於 33.3 ms。從專案開啟到首次完整呈現為 2,317.44 ms，GLB 解碼耗時 1,538.58 ms，GPU 建立資產與貼圖上傳耗時 12.4 ms。解碼完成前視窗已呈現 67 幀。環繞前後工作集為 344.65→346.80 MiB，Private Bytes 為 755.54→767.66 MiB。這是前後快照。共用資產佔用解碼快取 32.43 MiB，GPU 資產快取估算 43.09 MiB。[記憶體快照](target/phase6-qa/workshop-process-memory.json)

另測無繪製與 PNG 編碼的 1440×900 RGBA8 texture copy + map + unpack，各 200 次，Vulkan p50/p95 為 1.32/1.62 ms，DX12 為 1.92/2.67 ms。1440×900 Workshop RGB 的 PNG 編碼另取 40 筆，預設 debug 編碼到記憶體 p50/p95 為 933.48/953.53 ms。PNG 診斷在視窗執行緒編碼。[Vulkan 讀回](target/phase6-qa/gpu/copy_only-vulkan.log) · [DX12 讀回](target/phase6-qa/gpu/dx12/copy_only.log) · [PNG 編碼](target/phase6-qa/png-only.log)

### Core Library 串接契約

`NOT_RUN` 正式 Library 模型下載。Core 的 `Backend::load_library` 可用 `"mesh,dimensional"` 列出素材，並依回傳的檔案類型辨識 GLB。`load_tool_asset` 可取媒體資訊和 CDN URL。`save_url` 先以 `.bytes().await` 收完整 body，因此 Stage 需要以下具串流上限的介面。

```rust
// artcraft_core::backend::Backend
pub fn load_library_glb(&self, id: u64, token: String, max_bytes: std::num::NonZeroUsize);

// artcraft_core::backend::tools::ToolEvent
LibraryGlb {
  id: u64,
  token: String,
  result: Result<std::sync::Arc<[u8]>, LibraryGlbError>,
}

pub enum LibraryGlbError {
  NotSignedIn,
  InvalidToken,
  UnsupportedMedia,
  UntrustedCdn,
  TooLarge { limit: usize },
  RequestFailed(String),
}
```

Core 應以已登入的媒體查詢確認 token 對應 GLB mesh 或舊版 dimensional 素材。下載使用允許的 HTTPS CDN，逐跳檢查重新導向，並設逾時及逐段位元組上限。錯誤文字應排除憑證與簽署 URL。Acme 的 `LibraryModelSource` 測試用 Rust 原創 GLB 模擬回覆，涵蓋共用快取、場景替換與節點刪除。實際介面會顯示 Library 模型目前不可用。[Core 既有介面](../crates/desktop/artcraft_core/src/backend/mod.rs) · [來源契約](src/stage/assets.rs)

其他驗證限制為實際螢幕閱讀器朗讀與非 Windows 原生拖放 `NOT_RUN`。無法取得畫面座標的平台可用檔案選擇器。拖放以幾何三角形為準，遮罩透明處或單面背面仍可能被幾何射線命中。本階段支援靜態 GLB 2.0 三角網格及所列貼圖，動畫、骨架、外部資源、glTF extensions 與需要 alpha blending 的材質會回報不支援。

本機實作提交為 `b3bdc2e`、`f508474`、`9aef06d`、`d27088a`、`f12d0ef`。測試視窗已關閉，驗收檔案位於忽略的 `artcraft-acme/target/phase6-qa/`。

## Phase 7 · 3D Stage 里程碑 4

- `PASS` 文件中的 render camera 儲存位置、XYZ 旋轉、焦長和輸出像素。以固定 24 mm 垂直感光面計算 `fov_y = 2 × atan(24 / (2 × focal_mm))`，輸出寬高比決定水平視角，相機沿本地 −Z 取景。Orbit 視窗顯示視錐，**View through camera** 顯示置中的取景框，切回可延續原本的 orbit 視角。相機設定使用既有場景復原機制，新增並指定相機合為一筆指令。測試涵蓋舊版專案、復原及存檔重開。Windows 原生重開驗證 36 mm、4096×2304 及相機姿勢保留。[光學與相容性](../crates/desktop/artcraft_stage/README.md) · [原生操作](target/phase7-qa/native-ui.json) · [另存專案](target/phase7-qa/native-camera-roundtrip.stage.json)
- `PASS` **Save PNG** 從已提交的文件狀態取得幾何、相機和不可變的資產快照。獨立 worker 渲染與讀回，背景串流編碼後以同目錄暫存檔原子寫入。測試核對擷取前後的文件、選取、viewport 相機與 undo/redo，並確認後續編輯不會改動已排入工作的快照內容。視窗模式的診斷 PNG 也移到獨立背景執行緒。未登入即可在本機選擇目的地。[擷取測試](src/stage/tests.rs) · [原生診斷](target/phase7-qa/window-camera-preview.png)
- `PASS` 每邊 1–4096 像素，總數上限 9,437,184 像素。截圖工作同時只執行一筆。無效尺寸會在 GPU 配置前回報。錯誤測試涵蓋注入的裝置遺失與讀回映射失敗、實際的原子替換失敗，以及取消後保留原檔並清理暫存檔。Windows 原生測試也確認 Esc 關閉儲存對話框，或工作開始後以鍵盤取消，均會聚焦 **Retry capture**。重試使用當前的已提交場景和重新選定的目的地。[處理與回歸測試](src/stage/capture_worker.rs) · [原生重試紀錄](target/phase7-qa/native-ui.json)
- `PASS` 實際輸出 731×447、1440×900、4096×2304。731×447 的輸出和取景預覽中，青色物件邊界的最大正規化差異低於 0.10%。較寬的 4096×2304 輸出左緣可見額外球面，裁回相同視角時物件位置吻合。像素檢查確認留白無格線。另以 RTX 3060 渲染含貼圖 GLB 的場景，259×197、641×427 和 256×144 三種尺寸在強制輸入各種編輯輔助與選取時，擷取像素仍逐位元組相同。[場景再生](../crates/desktop/artcraft_stage/examples/PHASE7_FIXTURE.md) · [像素斷言](target/phase7-qa/pixel-assertions.json) · [GPU 測試](target/phase7-qa/capture-gpu/vulkan/capture.log) · [731×447](target/phase7-qa/shot-731x447.png) · [1440×900](target/phase7-qa/shot-1440x900.png) · [4096×2304](target/phase7-qa/shot-4096x2304.png)
- `PASS` 以實際畫面檢查兩種相機與 960×640@150%。首輪發現一般狀態按鈕文字截斷、視錐尖端落在畫面外，以及 AccessKit 沿用 orbit 說明。調整按鈕寬度、驗收相機位置和模式說明後重新驗證。獨立視覺審查 **94/100**，構圖 5、文字 5、色彩 5、間距 4、互動 4、風格與用途 5。最小窗的長專案名稱會縮略。AccessKit 提供相機 Inspector 群組、九個可聚焦與設定的欄位、相機模式狀態和擷取狀態。無重大缺陷。[初次 Orbit](target/phase7-qa/orbit-initial.png) · [最終 Orbit](target/phase7-qa/orbit-1440x900.png) · [預覽](target/phase7-qa/camera-1440x900.png) · [最小窗](target/phase7-qa/camera-960x640-dpi150.png) · [最終 AccessKit](target/phase7-qa/camera-960x640-dpi150.json)
- `PASS` Windows x64、Rust 1.99。四套件通過 `cargo build --locked --offline`、`cargo test --locked --offline` 和 `cargo clippy --locked --offline --all-targets --no-deps`。Stage 43 項、Acme 46 項、Core 50 項、Native 28 項通過，Native 有 1 項既有忽略。Stage 與 Acme 無 Clippy 警告，Core、Native 和上游依賴仍有既有警告。此階段沿用既有依賴。[建置](target/phase7-qa/build.log) · [四套件測試](target/phase7-qa/tests.log) · [四套件 Clippy](target/phase7-qa/clippy.log) · [Acme 最終測試](target/phase7-qa/acme-final-tests.log) · [Acme 最終 Clippy](target/phase7-qa/acme-final-clippy.log)

### RTX 3060 擷取量測

Windows dev build，RTX 3060 12 GB，驅動 610.88，Vulkan 4× MSAA。原生 1440×900 實體視窗使用 100% 渲染縮放，OS 設為 150%。GPU 讀回從專用的 copy submission 起算，包含複製、映射及移除列填充。PNG 計時涵蓋串流編碼與寫入暫存檔的編碼流程。原生樣本為雙圖元的相機場景。離屏樣本為含貼圖 GLB 與兩個圖元的場景，每尺寸三筆並列中位數。[原生量測](target/phase7-qa/native-capture.log) · [RTX 離屏量測](target/phase7-qa/capture-gpu/vulkan/capture.log)

| 輸出尺寸  | 原生讀回 (ms) | 原生 PNG (ms) | 離屏讀回中位數 (ms) | 離屏 PNG 中位數 (ms) | 目標估算 (MiB) |
| --------- | ------------: | ------------: | ------------------: | -------------------: | -------------: |
| 1440×900  |          2.01 |        142.66 |                2.87 |               143.88 |          49.55 |
| 4096×2304 |          9.56 |      1,013.29 |               12.76 |             1,031.39 |         360.00 |

4× MSAA 下，合法尺寸中估算的色彩、深度與 staging 配置上界約 361 MiB。驅動額外配置、viewport 及資產快取另計。比較相同離屏場景的 debug 編碼，固定無損 Sub filter 將最大尺寸的中位數由約 3,140 ms 降為 1,031 ms，樣本檔案由約 443 kB 增至 480 kB。原生最大尺寸擷取中，點擊 Snap 後按鈕立即變為 Snap off，當下仍可使用 Cancel capture。[互動時序](target/phase7-qa/native-ui.json)

### Core Library PNG 上傳契約

`NOT_RUN` 正式 Library PNG 上傳與里程碑 3 的 Library GLB 下載。現有 `Backend::upload_png` 固定使用 `is_intermediate_system_file: true` 並回傳 reference 事件。`Backend::load_library` 省略 `include_user_uploads` 且排除 `origin_category == "upload"`。Acme 以 `LibraryPngUpload` 和原創測試資料驗證上傳邊界，實際介面顯示 **Library upload unavailable**。[Acme 來源契約](src/stage/capture.rs) · [Core 既有介面](../crates/desktop/artcraft_core/src/backend/mod.rs)

```rust
// artcraft_core::backend::Backend
pub fn upload_library_png(
  &self,
  request_id: u64,
  png: Vec<u8>,
  file_name: String,
  title: String,
  idempotency_key: String,
);

pub fn load_library_with_uploads(&self, key: String, username: String, classes: &'static str, page: u32);

// artcraft_core::backend::Event
LibraryPngUploaded {
  request_id: u64,
  result: Result<UploadedMedia, LibraryPngUploadError>,
}

pub enum LibraryPngUploadError {
  NotSignedIn,
  InvalidPng,
  TooLarge { max_bytes: usize },
  RequestFailed(String),
}
```

Core 應使用已登入的非中繼 PNG 上傳，設定明確的私人可見性及位元組上限。與每份擷取綁定的 UUID 應跨重試保留。呼叫端應保留原始擷取內容或先驗證檔案摘要，再從本機路徑讀取。若已回傳媒體 token，預覽資料讀取失敗仍可由 Library 重新取得。Library 查詢應允許此使用者的上傳項目，同時保留既有產生結果的分頁行為。[Tauri 既有上傳路徑](../frontend/apps/artcraft/app/src/pages/PageScene/sceneOutputAdapter.ts)

實體螢幕閱讀器朗讀、非 Windows 原生介面和實機 GPU 裝置遺失 `NOT_RUN`。舊 Web 相機若無原生尺寸，採 1440×900，Web 的原始比例資料仍留在來源中。驗收只涵蓋里程碑 4。實作提交為 `01d5225`、`79ae446`、`8f3aa6b`。測試視窗已關閉，驗收檔案在忽略的 `artcraft-acme/target/phase7-qa/`。
