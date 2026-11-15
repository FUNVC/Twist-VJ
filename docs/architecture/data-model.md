# データモデル(案)

> 状態:**案**。オーナーの確認前。照合の状態(§6)は検証ステップ1の結果を見て見直す。
> 仕様は `docs/product/spec.md`、前提は `tech-notes.md` と `docs/archive/handoff-v1.md` の §6・§7。
> 「要確認」と書いた箇所は、仕様に書かれていないことを監督が仮に置いたもの。

## 1. 全体の形

- **エンジンが正、UIは写し。** 状態はエンジンだけが書き換える
- UI(と将来の MIDI・OSC)は **コマンド** を送る。エンジンは **状態の差分** を返す
- 調整できる値はすべて **パラメーター**。直接フィールドを書き換える経路を作らない
- 保存されるもの(セット)と、実行中だけ存在するもの(再生位置、照合の状態)を分ける

```
UI ──Command──▶ エンジン ──StateDelta──▶ UI
                  ▲
照合(音声スレッド)──MatchEvent──┘
```

照合はエンジンの外(`crates/match`)にあり、エンジンから見るとUIと同じ「コマンドを送ってくる相手」。
自動レイヤーの中身を入れる権限を持つこと以外に特別扱いはない。

## 2. 識別子

| 型 | 対象 | 備考 |
|---|---|---|
| `LayerId` | レイヤー | 並べ替えても変わらない。重ね順は別に持つ |
| `ClipId` | クリップ | グリッドの位置を動かしても変わらない |
| `TrackId` | ライブラリのMV | ファイルの内容から決める(パスが変わっても同じ)。要確認 |
| `ParamId` | パラメーター | 持ち主+名前。例:`layer/<LayerId>/opacity` |

## 3. セット(保存される)

```
Set
├─ layers: Vec<Layer>          並び順 = 重ね順(先頭が一番下)
├─ clips:  Vec<Clip>
├─ library: LibraryConfig      監視フォルダ
├─ matching: MatchConfig       切り替えモード、再解析の間隔、遅延補正
└─ output: OutputConfig        出力先、内部解像度
```

### レイヤー

```
Layer
├─ id: LayerId
├─ kind: Auto | Manual         Auto はセットに必ず1つ
├─ name, color                 遠目で見分けるための色
├─ link: Always | WhenNoMatch  Manual のみ。連動設定
└─ パラメーター: opacity, blend_mode
```

- 重ね順・不透明度・ブレンドは `kind` を見ない(仕様:種類を区別しない)
- `link = WhenNoMatch` のレイヤーは、照合が当たっている間は不透明度0へフェードし、デコードを止める。
  ユーザーが決めた `opacity` とは別に、エンジンが **連動による係数(0〜1)** を掛ける。
  ユーザーの値を書き換えないので、戻ったときに元の濃さになる

### クリップ

```
Clip
├─ id: ClipId
├─ source: 動画ファイルのパス
├─ slot: (LayerId, 列)         グリッド上の位置
└─ パラメーター: speed, loop
```

- グリッドは **行=手動レイヤー、列=クリップ** とする。あるクリップを起動すると、その行のレイヤーの中身が入れ替わる(要確認)
- 自動レイヤーはグリッドに行を持たない。代わりに状態表示を持つ

## 4. パラメーター

```
Param
├─ id: ParamId
├─ kind: Float{min,max} | Bool | Choice{選択肢}
├─ default
└─ base: 現在の値(ユーザーが決めた値)
```

- MVPでは `実効値 = base`。将来は `実効値 = base に MIDI・モジュレーションを重ねたもの` になる。
  今から `base` と実効値を分けておき、描画は実効値だけを読む
- 連動のフェードや切り替えのフェードは **パラメーターではない**。エンジン内部の一時的な係数として持つ
- ダブルクリックで初期値に戻す、Shift で微調整、などの操作はウィジェット側の話で、ここでは `SetParam` 1種類

## 5. コマンド

| コマンド | 内容 | Undo |
|---|---|---|
| `SetParam(ParamId, 値)` | 値の変更。ドラッグ中の連続した変更は1回にまとめる | ○ |
| `AddLayer` / `RemoveLayer` / `MoveLayer` | 手動レイヤーの追加・削除、重ね順の変更(Auto も動かせる。削除はできない) | ○ |
| `SetLayerLink(LayerId, link)` | 連動設定 | ○ |
| `AddClip` / `RemoveClip` / `MoveClip` | グリッドの編集 | ○ |
| `TriggerClip(ClipId)` / `StopLayer(LayerId)` | クリップの起動・停止。mouse down で送る | × |
| `SetMatchMode(Auto \| Confirm)` | 切り替えモード | × |
| `ConfirmMatch` / `RejectMatch` | 確認待ちモードでの確定・却下 | × |
| `Relock` | 手動の再ロック | × |
| `Nudge(±ms)` | 手動ナッジ | × |
| `ReleaseMatch` | いま出ているMVを下げて待機に戻す(「いつでも人間が勝てる」) | × |
| `SetLatency(ms)` | 遅延補正 | ○ |
| `LoadSet` / `SaveSet` | セットの読み書き(採否はオーナー確認待ち) | × |

- **編集は Undo できる。本番中の演奏操作は Undo しない**(起動したクリップを「取り消す」と前の映像が突然戻るため)。
  「直前の切り替えの取り消しキー」は未決事項にあり、採用するなら Undo とは別のコマンドにする
- コマンドは名前と引数を持つ値にする。将来の全操作検索・OSC からの呼び出しに使う

## 6. 照合の状態(実行中だけ存在する)

```
MatchState
├─ Listening                              待機。聴いているが何も当たっていない
├─ Pending  { track, anchor, confidence } 確認待ちモードで、確定キーを待っている
├─ Locked   { track, anchor, confidence, since, last_check }
└─ Releasing{ track, ... }                外れた・尺が終わった。フェードアウト中

anchor = { input_time, track_pos, rate }
  input_time  基準時計での時刻(音がマイクに入った時刻)
  track_pos   そのとき原曲上で鳴っていた位置(秒)
  rate        再生速度(1.0 = 等速)
```

映像の再生位置は毎フレームこの式で決まる。状態として位置を積み上げない:

```
video_pos(now) = track_pos + (now - input_time + latency + nudge) × rate
```

- `latency` は遅延補正(会場ごとに1つの値)、`nudge` は手動ナッジの累積
- 再解析は **anchor を新しいものに置き換える** 操作。置き換えで生じる位置の差が小さければ、
  一時的に速度を変えて追いつかせ、大きければ切り替える(しきい値は検証ステップ3で決める)
- 次の曲の検出はロック中も動き続ける。別の曲が当たったら、新しい `Locked`(または `Pending`)に移る
- 状態の遷移とその理由(確信度が下がった、尺が終わった、ユーザーが下げた)はUIに差分として流す。
  自動レイヤーの状態表示はこれを写すだけ

詳細は [ADR 0001](adr/0001-sync-by-anchor.md)。

### 照合が出すイベント

| イベント | 内容 |
|---|---|
| `Matched { track, anchor, confidence }` | 新しい曲に当たった |
| `Refined { anchor, confidence }` | ロック中の曲の再解析結果 |
| `Lost` | ロック中の曲が聞こえなくなった |

エンジンは切り替えモードと確信度のしきい値を見て、これを状態の遷移に変える。照合の側は映像のことを知らない。

## 7. ライブラリ(実行中+キャッシュ)

```
Track
├─ id: TrackId
├─ path, duration
└─ index: 未解析 | 解析中 | 済み | 失敗(理由)
```

- 照合データはセットには入れず、キャッシュとして別に保存する(作り直せるため)
- 同じ曲のMVが複数あるときの選び方は未決(`docs/product/open-questions.md`)

## 8. まだ決めていないこと

- セットのファイル形式
- 照合データの中身とキャッシュの形式(検証ステップ1の結果で決める)
- `TrackId` の決め方
- グリッドの行と手動レイヤーの対応(§3 の「要確認」)
- Key Shift に対応する場合、`anchor` に音の高さのずれを持たせるか
