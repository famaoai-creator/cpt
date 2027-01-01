# 開発文書

CPT 自体を開発するための文書です。CPT の使い方と仕様はここに書きません（[文書の入口](../README.md)）。

| 知りたいこと | 文書 |
|---|---|
| いま何が出来ているか | [status.md](status.md) |
| 次に何をするか、何が決まっていないか | [roadmap.md](roadmap.md) |
| なぜその形にしたか | [decisions/](decisions/)（1件1ファイル） |
| 調査、検討の経緯、比べた案 | [notes/](notes/)（設計の記録。仕様ではない） |
| 変更の規則 | [development-policy.md](../development-policy.md) |
| ある時点のコードのレビュー | [reviews/](../reviews/) |

食い違うときは、コード、[reference/](../reference/) と [core-surface.md](../core-surface.md)、`status.md`、`notes/` の順に信じます。

## 書き方

`docs/development/` の Markdown は、次の項目で始めます（この README を除く）。`tests/docs.rs` が確かめます。

```
---
type: decision
state: accepted
checked: 2027-01-01
---
```

| `type` | 置き場所 | `state` |
|---|---|---|
| `status` | `status.md` | `current` |
| `roadmap` | `roadmap.md` | `current` |
| `decision` | `decisions/` | `accepted`、`superseded` |
| `design-note` | `notes/` | `proposed`、`partial`、`implemented`、`superseded` |

`checked` は、書いてあることを最後にコードと照らし合わせた日です。文言だけを直したときは変えません。

- **予定を足す**：`roadmap.md` に1行足します。長い検討は `notes/` に書き、そこから指します。
- **実装した**：`roadmap.md` から行を消し、`status.md` の行を直します。元の `notes/` があれば `state` も直します。利用者に見える変更は [docs/changes/](../changes/README.md) にも書きます。
- **決めた**：`decisions/` に1つのファイルを足し、`roadmap.md` に未決の行があれば消します。
- **決定を変えた**：古い決定を `superseded` にし、新しい決定へのリンクを書きます。古いファイルは消しません。
