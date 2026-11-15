# コンポーネント(ネイティブ実装用)

> 正:このファイルと `tokens.json`。Figma(`VJ Design System` の **VJ Components** ページ)は見た目の参考。
> 状態の一覧は `ui-brief.md` §6 に対応する。値は必ず `tokens.json` のトークン名で書く。

## 実装の約束(iced 0.14 に収まる表現だけを使う)

- 背景は単色か2色の線形グラデーション。ぼかし・ブレンドモード・ノイズは使わない
- 枠は4辺同じ太さ+角丸。片側だけの線は高さ1pxの区切り(`color::BORDER_SUBTLE`)で描く
- 影は1層・広がりなし。発光(glow)はオフセット0の影で、**状態の表示だけ** に使う(押した瞬間・確認待ち・ドロップ先)
- 半透明はトークンにしない。使う側で `Color::scale_alpha` をかける
- hover / pressed / disabled は style 関数の `Status` で切り替える。アニメーションは不透明度の変化だけ、`motion::MAX`(150ms)以内
- 数値はすべて JetBrains Mono。桁が変わる数値は右揃え+固定幅
- **状態を色だけで伝えない**:どの状態にもアイコンの形か言葉がつく
- メーター・円弧・波形は `canvas` で描く

## アイコン

`icon/*`(16px、線幅 2/24)。SVG を `iced::widget::svg` で描き、色は親の文字色に合わせて上書きする。
mic, mic-off, monitor, settings, grip, loop, lock, listening, pending, releasing, check, x, alert, loader, circle-dashed, file-missing, plus, stop, link, eye, eye-off, folder, chevron-down, chevron-right, relock, cpu, drop, panel, music, nudge, eject

## 一覧

| コンポーネント | 状態(Figma の variant) | 主なトークン | 備考 |
|---|---|---|---|
| Clip | Normal / Hover / Playing / Pressed / Loading / Missing / Empty / Drop Target | `SIZE_CLIP_WIDTH`×`SIZE_CLIP_HEIGHT`、`RADIUS_ELEMENT`、枠 `BORDER_SUBTLE`→Hover `FOCUS_HOVER_TARGET`(2px)→Playing `ACCENT_DEFAULT`(2px) | mouse down で起動。Pressed は「もう鳴っている」:再生中バッジと進捗が即座に出て、`CUE_DEFAULT` のフラッシュ(不透明度0.3)が `motion::BASE` で消える。右上にループ・再生速度の印。キャプション左の帯=レイヤー色 |
| Layer Strip | Manual:Normal / Hover / Selected / Linked Hidden / Empty / Dragging ・ Auto:Normal / Hover / Selected / Dragging | `SIZE_LAYER_STRIP`×`SIZE_LAYER_ROW`、レイヤー色の帯4px | 中身:つかみ・サムネ(64×36)・名前・ブレンド・連動スイッチ(手動のみ)・不透明度・停止(手動のみ)。Linked Hidden はサムネに eye-off と「連動で非表示(MV再生中)」の文(`STATE_LOCKED`)。自分で不透明度0にした状態と見分ける |
| Auto Row Summary | Listening / Pending / Locked / Releasing | 高さ `SIZE_LAYER_ROW`、Pending は面 `STATE_PENDING_MUTED`+枠 `STATE_PENDING`+glow/cue | 自動レイヤー行の右側。行は要約、詳細は Match Panel |
| Match Panel | Listening / Pending / Locked / Releasing | 幅 `SIZE_SIDE_COLUMN`(最小 `SIZE_SIDE_COLUMN_MIN`) | D 自動照合パネル。下の「Match Panel」を参照 |
| Output Preview | Live / Stopped / No Output | 背景 `BACKGROUND_MONITOR`、16:9固定 | 出力先なしは `DANGER_DEFAULT` の破線枠+monitor アイコン+直し方の文 |
| Fader(既存) | Default / Hover / Active / Disabled / **Fine** / **Modified** | トラック4px、つまみ10×20 | Fine=Shift+ドラッグ中(`CUE_DEFAULT`)。Modified=初期値と違う(溝に初期値の目印)。ダブルクリックで初期値、ホバー中ホイールで増減 |
| Knob | Default / Hover / Drag / Fine / Disabled / Modified | 36px、円弧 270° | 遅延補正など。Fine は値の桁が1つ増える。Modified は値を `TEXT_ACCENT` にし、溝に初期値の点 |
| Blend Select | Closed / Open / Item Hover | 高さ `SIZE_CONTROL_SM`、メニュー `BACKGROUND_OVERLAY`+elevation/overlay | `pick_list`。項目は提案(Normal / Add / Screen / Multiply / Overlay / Lighten) |
| Segmented Switch | Value A/B × Default / Hover / Disabled | 高さ `SIZE_CONTROL_SM`、選択側 `ACCENT_MUTED` | 連動(常に表示 / MVがないときだけ)、切り替えモード(自動 / 確認待ち)。両方の言葉を常に見せる |
| Level Meter | Silent / OK / Clip | 20セグメント:1–14 `METER_OK`、15–17 `METER_HOT`、18–20 `METER_CLIP` | 無音は mic-off+「無音」、過大は「過大」を併記 |
| Confidence Meter | Low / Mid / High | 5本の棒(本数=強さ)、色は `METER_CLIP`/`METER_HOT`/`METER_OK` | 「確信度 低/中/高」の言葉つき |
| State Badge | Listening / Checking / Pending / Locked / Releasing / Unanalyzed / Analyzing / Done / Failed | 高さ20、`RADIUS_INNER` | アイコン+日本語+色。Checking は待機→ロックの約1.5秒 |
| Keycap | Normal / Emphasized / Pressed | `SIZE_KEYCAP`、`vj/mono/caption` | Emphasized=いま押すべき(glow/cue) |
| Key Hint | Normal / Emphasized / Pressed | Keycap+`vj/label` | F キーヒントの1項目 |
| Key Button | Default / Hover / Emphasized / Pressed / Disabled | 高さ `SIZE_CONTROL_MD` | キーが見えるボタン。使えない状態でも消さずに Disabled で残す(位置を動かさない) |
| Library Row | Unanalyzed / Analyzing / Done / Failed / Locked | 高さ32 | 失敗は理由つき。Locked はいま出ている曲(`STATE_LOCKED_MUTED` の面+lock) |
| Button / Number Field / Toggle / Tab / Panel Header / Parameter Row(既存) | 既存のとおり | | 標準部品 |

MVP外として **VJ Archive** ページへ移したもの:Beat Indicator、BPM Display、旧 Clip Slot(Clip に置き換え)。

## Match Panel(D 自動照合パネル)

上から順に:

1. **ヘッダー**:「自動照合」+キー `M`+切り替えモードのスイッチ(自動 / 確認待ち)
2. **ヒーロー**:サムネ 192×108+状態バッジ+曲名(`vj/title`)+1行の説明
   - 待機:破線の枠に、入力に反応する控えめな波形(`motion::PULSE_PERIOD` で不透明度だけ揺らす)
   - 確認待ち:パネル全体を `STATE_PENDING` の枠と glow/cue で光らせる。確信度メーター。**確定(Enter)・却下(Esc)を高さ48の大きなボタンで**
   - ロック中:進捗バー(6px)、`再生位置 / 全体`、**MV残り**を `vj/mono/meter`(32px)で最大の数字に。詳細=速度、Key Shift、確信度、合わせ直してからの時間、次の再解析まで、ナッジ累積(0 のときは `TEXT_DISABLED`)。ズレを直している間だけ1行の控えめな表示
   - 解除中:サムネを薄め、フェードの残りをバーと秒数で出す
3. **操作**(常に見せる):再ロック `R` / ナッジ − `[` / ナッジ + `]` / MVを下げる `Del`。確認待ちのときだけ確定・却下が前に出る
4. **設定の読み取り表示**:再解析の間隔、遅延補正。変更は設定パネルで

1366×768 では右カラムが `SIZE_SIDE_COLUMN_MIN` になり、サムネ・説明文・設定の読み取り表示・「合わせ直し」「次の再解析」を隠す(コンパクト表示。§「追加したいもの」参照)。

## キー(仮)

確定割り当ては未決。モックでは次の仮キーを使った。

| キー | 意味 | 対象 |
|---|---|---|
| Space | クリップを起動 | マウスカーソルの下のクリップ |
| S | レイヤーを停止(空にする) | マウスカーソルの下のレイヤー |
| R | 再ロック | 自動照合 |
| [ / ] | ナッジ −/+ | 自動照合 |
| Del | MVを下げる | 自動照合 |
| M | 切り替えモード | 自動照合 |
| Enter / Esc | 確定 / 却下 | 確認待ちのときだけ |
| F2 | 設定パネル | |

ショートカットの対象は、対象側に `FOCUS_HOVER_TARGET` の2px枠、F キーヒントの右端に「キーの対象: レイヤー › クリップ」を出して示す。
