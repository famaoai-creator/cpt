// cpt console: the settings. A side bar (search, then "home", what you want to do, the
// items, the raw files), and one pane. Every choice comes from cpt's answers (cpt agents,
// cpt connections, cpt label show, the projects' forms): the page names no agent, model or
// effort itself. A saved change shows where it stands: draft → waiting for the person's
// accept → in effect, as cpt reads it again.
//
// The page's helpers come in `E` (from app.js): nothing here is global.

import { compartmentTables, entryless, fillEntry, followScopes, formRoles, missing, programOf, quickValues, scopedChoices, isSet, setupSteps, unfinished, usedCompartments } from "./setup.js";

const W = {
  ja: {
    search: "設定を検索", home: "ホーム", want: "やりたいこと", items: "項目", advanced: "詳細",
    ai: "AI（LLM・モデル）", compartments: "コンパートメント", connectors: "コネクタ", devices: "音声・機器", look: "見た目", layouts: "レイアウト", keys: "キー",
    operator: "運用者のファイル（直接）", file: "console.toml（直接）", ext: "拡張",
    kitsTitle: "キットでできること", noKits: "入っているキットはありません", noKitsHint: "スキル付きキットは共通区画が必要です。なければ管理ルートで cpt new common を実行し、cpt kit install <フォルダ> で入れます。入れると、ここに準備の手順が出ます。",
    left: (n) => `あと ${n} つ`, ready: "準備OK", openKits: "キットの画面を開く",
    pending: "承認を待っている変更", pendingHint: "次は責任を引き受ける操作です。内容を確かめてから承認してください。承認するまで、この変更に頼る自動の処理は止まっています。",
    nothingPending: "承認を待っている変更はありません", checks: "確かめること", allGood: "問題は見つかっていません",
    needsLogin: "この機械にあるが、まだ使えません", notInConn: "見つかったが契約がありません",
    draft: "下書き", waiting: "承認待ち", effective: "有効", nextLaunch: "次にセッションを起動したときから効きます",
    machine: "この機械で使えるもの", contracts: "契約（connections.toml）", contractsHint: "契約は、どのエージェントをどのモデル・エフォートで使うかの決まりです。コンパートメントの allow で名前を許すと使えます。",
    newContract: "新しい契約", name: "名前", agent: "エージェント", model: "既定のモデル", tier: "区分", allTiers: "すべて",
    fast: "速い", balanced: "標準", deep: "深い", other: "その他（入力）", otherId: "モデル ID", allowed: "使ってよいモデル", noLimit: "制限しない（どのモデルも）",
    otherIds: "そのほかの ID（カンマ区切り）", effort: "既定のエフォート", unset: "（なし）", noEffort: "このエージェントはエフォートを取りません（モデルの名前で決まります）",
    save: "保存", remove: "外す", makeContract: "契約を作る", addConn: "契約に足す", defined: "契約あり", builtinNote: "組み込み（設定するときは契約を作ります）",
    windows: "モデルの一覧・コンテクストの窓（models.toml）", windowsHint: "アダプターがモデル一覧を示さないときは、ここでエージェント・モデル ID・区分を登録すると選べるようになります。コンテクストは分かるときだけで構いません。末尾の * で前方一致。",
    modelId: "モデル ID", context: "コンテクスト", output: "出力", yours: "あなたの設定", builtin: "アダプター", noModels: "このエージェントはモデルの一覧を示しません。下の「モデルの一覧・コンテクストの窓」で、エージェント・モデル ID・区分を登録するとここに出ます。コンテクストは分かるときだけで構いません。",
    addModel: "モデルを登録", addModelHint: "エージェントを選び、モデル ID と区分を入れると、そのエージェントの選択肢に出ます。コンテクスト・出力は分かるときだけ。エージェントを選ばない場合は、窓を足すためコンテクストが必要です。",
    modelNeeds: "エージェントを選ぶか、コンテクストを入れてください",
    compartment: "コンパートメント", newCompartment: "新しいコンパートメント", newCompartmentHint: "cpt new と同じ作成です。allow が空の安全な状態で作られ、監査ログに残ります。作ったあと、この画面で使ってよい AI・接続と役割を設定します。",
    compartmentName: "名前（例: company-a）", until: "終わる日（任意）", grace: "猶予（任意）", end: "終わったとき", endStop: "止める", endClose: "畳む", create: "作る", created: "コンパートメントを作りました",
    startHere: "AI と拡張の設定", startHereHint: "手動の仕事には AI の設定は不要です。1. コンパートメントを作る 2. コンパートメントで AI を許す 3. 選んだ AI のプログラムを確認する 4. 画面が使う拡張を登録する。権限を広げる保存だけ、もう一度確認が出ます。",
    stepCompartment: "作業の領域（コンパートメント）を作る", stepCompartmentHint: "会社・案件・用途ごとに分けると、権限と成果物を混ぜずに済みます。",
    stepAI: "選んだ AI のプログラムを確認する", stepAIHint: "サインイン済みか、契約があるかを見ます。モデルが出ないエージェントは、モデル ID を登録して選べるようにします。",
    stepAllow: "コンパートメントで AI を許す", stepAllowHint: "allow は広い許可、roles はその中で役割ごとに狭める設定です。既定の接続先は allow の先頭の LLM です。",
    stepExtension: "窓口などの拡張パネルを登録する", stepExtensionHint: "レイアウトが使う拡張を登録します。登録すると有効になります。登録時にプログラムは実行されません。",
    openStep: "開く",
    allow: "使ってよいもの（allow）", allowHint: "このコンパートメントの作業が使ってよい LLM・接続。最初は使う LLM を1つ許せば十分です。役割（roles）はあとで狭めるものです。", allowMore: "そのほか（ホスト名など、カンマ区切り）",
    roles: "役割", rolesHint: "役割は allow の中から、使えるもの・書ける場所を狭めます。", addRole: "役割を足す", roleName: "役割の名前",
    narrowNot: "狭めない（allow のまま）", pick: "選ぶ", noneAtAll: "何も使わない", llms: "使う LLM", conns: "使う接続", write: "書けるフォルダ", writeAny: "制限しない", writeNone: "書かない",
    writeMore: "そのほかのフォルダ（カンマ区切り）", shell: "シェルを使う", instr: "最初に渡す指示のファイル", raw: "ラベルを直接編集",
    widens: "この変更は権限を広げます", widensHint: "広げる変更は人の判断です。規則やセッションからはできません。保存すると監査ログに残ります。", widenSave: "広げて保存する",
    narrows: "狭めるだけの変更です", saved: "保存しました", savedOn: "保存しました。有効になりました", saveOn: "保存して有効にする", savedWaiting: "保存しました。承認すると有効になります", notSaved: "保存できません", labelSaved: "ラベルを書きました（監査ログに残ります）",
    voice: "声で入力する（押して話す）", voiceOn: "使えます：上の 🎙 を押している間だけ録音し、文字にして入力欄に入れます（自動では送りません）。",
    voiceOff: "まだ使えません：ext/console.toml に [cpt.uses.dictate] を書くか、設定 › 拡張で文字起こしのプログラムを登録してください。",
    voiceHow: "登録の例", forms: "拡張の設定", noForms: "入っている設定フォームはありません", formsHint: "拡張自身の設定を、生の TOML ではなく項目で決めます。「保存して有効にする」で使えるようになります。",
    availableForms: "入れられる設定フォーム", availableFormsHint: "この機械に入っているプロジェクトが出している console.form.json です。フォームはデータとして読むだけで、プログラムは実行しません。入れると、そのまま設定を始められます。",
    installForm: "このフォームを入れる", formNow: "状態", formConflict: "登録が別のものを指しています。直接開いて確かめてください。",
    formNotInstalled: "未インストール", formCurrent: "インストール済み", formUpdate: "更新あり", formAssetMissing: "本体なし",
    setupInstall: "フォームを入れる", setupAllow: "フォームを承認", setupFill: "項目を決めて有効にする", setupAccept: "設定を承認", setupDone: "設定は有効です",
    leftTitle: (t, n) => `${t} はまだ使えません（残り ${n} 手順）`, leftNext: (s) => `次は「${s}」です。`, leftGo: "続きを設定する", quick: "まとめて有効にする", quickHint: "使うコンパートメントを選ぶと、必要な役割と設定を一度に用意し、有効にします。", quickIn: "使うコンパートメント", quickNoAI: "使える AI がまだありません", quickWill: "行うこと", quickForm: "設定フォームを入れる（または新しい版にする）", quickSettings: (f) => `${f} に設定を書く`, quickPanels: (n) => `画面のパネルを登録する：${n}`, quickRole: (c) => `${c} のラベルに役割を足す`, quickRun: "この内容で有効にする", quickPick: "コンパートメントを1つ以上選んでください", quickNone: "選べるコンパートメントがありません。コンパートメントの設定で、使ってよい AI を選んでください。", quickDone: (t) => `${t} を使えるようになりました`, quickAbsent: (p) => `画面を出すプログラム ${p} が見つかりません。設定はできますが、${p} を cpt と同じ場所に入れるまで使えません`, unread: "読めません", unreadHint: "見るだけの画面なので、いまの設定を読めません。操作できる画面を開くと表示します。", noEntries: (t) => `「${t}」が空なので、まだ動きません`, noEntriesHint: (c) => `状態を持つ範囲に選んだ ${c} の項目を足してください。使わないなら、範囲から外します。`, addThese: "この項目を足す", formOld: "このフォームには新しい版があります", formOldHint: "更新すると、新しい項目と案内が使えます。いまの設定は変わりません。", updateForm: "フォームを更新する",
    setupBlocked: "承認待ちの変更があるあいだは編集できません。この画面の上の「承認する」を押すと続けられます。",
    backTo: (t) => `← ${t} に戻る`, required: "必須", notSet: "未設定", fillFirst: "まだ入っていない必須の項目があります", discard: "下書きを捨てる",
    draftKept: "保存していない下書きです。ほかの設定を開いても、この画面を閉じるまで残ります。",
    needRoles: (c) => `${c} に、必要な役割がまだありません`, makeRoles: "役割を作る", makeRolesHint: "ラベルに次の役割を足します。すでにある役割は変えません。", rolesFirst: "役割を作ると、ここで選べます。",
    roleWrites: (w) => (w.length ? `書ける場所: ${w.join(", ")}` : "書き込みなし"), rolesFor: (t) => `${t} の役割を足す`, rolesForHint: "書ける場所とシェルの有無を確かめてから保存します。", rolesThere: "必要な役割はもうあります",
    needAI: (c) => `${c} で使える AI がまだありません`, needAIHint: "役割は AI として動きます。コンパートメントの設定で、使ってよい AI を1つ以上選んでください。",
    scopeUsed: "項目があるコンパートメントは自動で入り、外せません。", formsNext: "登録したあとに決める設定",
    rolesMissing: "このフォームはラベルの役割を使います", rolesMissingHint: "まだ役割がありません。先にコンパートメントで役割を作ってください。", openCompartments: "コンパートメントの設定へ",
    addEntry: "追加", entryName: "名前（英数字・-・_）", noEntryChoices: "追加できる選択肢はありません", badEntryName: "名前は英数字・-・_で入れてください", viewOnly: "見るだけ", viewOnlyHint: "端末で cpt-console gui を起動すると、この画面から設定・承認ができます。",
    accept: "承認する", loading: "読み込み中…", noResults: "見つかりません",
    theme: "テーマ", style: "デザイン", density: "密度", comfortable: "ゆったり", compact: "詰める", accent: "アクセント色", scale: "文字の大きさ",
    behaviour: "動き", locale: "言語", seconds: "更新の間隔（秒）", start: "最初に開くレイアウト", surface: "質問に答える拡張", noSurface: "（なし：拡張の質問は端末で答えます）",
    styleHint: "Kyberion のデザインスタイル（KDS）", accentHint: "既定（#2f6fed）ならスタイルの色のまま",
    extPanels: "拡張のパネル", extViews: "表示スクリプト", fileHint: "コメントは残ります。保存の前に検査します。",
    extSetup: "拡張の登録", extSetupHint: "レイアウトが使うパネルをここで登録できます。書き込むのは ext/console.toml だけで、プログラムは登録時に実行しません。登録すると有効になります。ほかの変更が待っているときは、内容を確かめて承認します。",
    extUsedIn: "使っている画面", extNoUse: "画面では未使用", extMissing: "未登録", extWritten: "書き込み済み", extActive: "有効", extStatic: "静的パネル", extProgram: "プログラム", pinChanged: "プログラム変更", pinMissing: "プログラムなし",
    editRegistration: "この内容を編集", registerThis: "このパネルを登録", noExtPanels: "レイアウトが使う拡張パネルはまだありません",
    panelPresets: "見つかったプログラムから入れる", usePreset: "この内容にする", manualPreset: "手で入力する",
    panelName: "パネル名", panelTitle: "表示名", programPath: "プログラム（絶対パス）", argsLines: "引数（1行に1つ）", argsHint: "シェルではなく直接実行するため、引用符は付けません。空白を含む引数も1行に書けます。", timeoutSec: "上限（秒）",
    replaceExisting: "同じ名前の登録を置き換える", writeRegistration: "登録を書く",
    extCommand: "実行するもの", extSha: "ピン留め", extParseError: "登録ファイルが読めません。直接編集で直すか、ここで置き換えてください。", extReadError: "登録ファイルを読めません",
    voiceRegister: "音声入力の登録", voiceRegisterHint: "押して話す音声入力に使うプログラムです。こちらも登録時には実行せず、sha256 でピン留めします。",
    noDesk: "窓口のプログラム（cpt-desk）が見つかりません", noDeskHint: (d) => `見つかると「窓口の2つを一度に登録」が出ます。cpt のソースで次を実行し、できた cpt-desk を ${d} に置いて、この画面を開き直してください。別の場所にあるなら、下の「プログラム」に絶対パスを入れます。`,
    presetDesk: "窓口とスレッド（desk）", presetDeskChat: "窓口との会話（desk-chat）", presetDeskPair: "窓口の2つを一度に登録", presetDeskPairHint: "2つの登録を1回の変更として書きます。すでにある同じ名前の登録は、新しいピン留めで置き換えます。", presetVoice: "音声入力（cpt-voice・local）",
    openRawRegistration: "登録ファイルを直接開く",
    advShow: "高度な設定",
    progress: (d, t) => `${d} / ${t} 完了`,
    roleWriteNone: "書込なし",
    roleWriteAny: "書込制限なし",
    roleShellOn: "シェル可",
    roleShellOff: "シェルなし",
    lookPresets: "かんたん切り替え",
    lookPresetsHint: "テーマ・デザイン・密度をまとめて切り替えます",
    presetStd: "標準・くっきり",
    presetDark: "ダーク集中",
    presetCompact: "コンパクト高密度",
  },
  en: {
    search: "Search settings", home: "Home", want: "What you want to do", items: "Items", advanced: "Advanced",
    ai: "AI (LLMs, models)", compartments: "Compartments", connectors: "Connectors", devices: "Voice & devices", look: "Look", layouts: "Layouts", keys: "Keys",
    operator: "Operator's files (raw)", file: "console.toml (raw)", ext: "Extensions",
    kitsTitle: "What kits do", noKits: "No kit is installed", noKitsHint: "Install one at a terminal with cpt kit install <folder>; its steps show here.",
    left: (n) => `${n} to go`, ready: "Ready", openKits: "Open the kits",
    pending: "Changes waiting for your accept", pendingHint: "Next is an act of responsibility: look at the change, then accept it. Until then, what relies on it is stopped.",
    nothingPending: "No change waits for your accept", checks: "To look at", allGood: "Nothing found",
    needsLogin: "On this machine, not usable yet", notInConn: "Found, with no contract",
    draft: "Draft", waiting: "Waiting for accept", effective: "In effect", nextLaunch: "Applies from the next session launched",
    machine: "Usable on this machine", contracts: "Contracts (connections.toml)", contractsHint: "A contract says which agent runs with which model and effort. A compartment's allow names it to use it.",
    newContract: "New contract", name: "Name", agent: "Agent", model: "Default model", tier: "Tier", allTiers: "All",
    fast: "Fast", balanced: "Balanced", deep: "Deep", other: "Other (type it)", otherId: "Model id", allowed: "Models it may use", noLimit: "No limit (any model)",
    otherIds: "Other ids (comma separated)", effort: "Default effort", unset: "(none)", noEffort: "This agent takes no effort (its models name it)",
    save: "Save", remove: "Remove", makeContract: "Make a contract", addConn: "Add as a contract", defined: "has a contract", builtinNote: "Built in (make a contract to set it)",
    windows: "Model list & context windows (models.toml)", windowsHint: "When an adapter lists no models, register its agent, model id and tier here and they become choices. Context is needed only when known. A trailing * covers versions.",
    modelId: "Model id", context: "Context", output: "Output", yours: "Yours", builtin: "Adapter", noModels: "This agent lists no models. Register its agent, model id and tier below in “Model list & context windows”; context is needed only when known.",
    addModel: "Register a model", addModelHint: "Choose the agent, then give the model id and tier; it becomes one of that agent’s choices. Context and output are needed only when known. With no agent, context is required because the row only sets a window.",
    modelNeeds: "Choose an agent or give a context",
    compartment: "Compartment", newCompartment: "New compartment", newCompartmentHint: "The same creation as cpt new. It starts with an empty allow and is recorded in the audit log. Then use this page to allow AI/connections and narrow roles.",
    compartmentName: "Name (for example: company-a)", until: "Ends on (optional)", grace: "Grace (optional)", end: "When it ends", endStop: "Stop", endClose: "Close", create: "Create", created: "Compartment created",
    startHere: "AI and extension setup", startHereHint: "Manual work needs no AI setup. 1. make a compartment 2. allow an AI in the compartment 3. check its program 4. register the extensions the layouts use. Only a widening save asks again.",
    stepCompartment: "Make a compartment", stepCompartmentHint: "Separate companies, projects or kinds of work so permissions and artifacts do not mix.",
    stepAI: "Check the selected agent program", stepAIHint: "See whether it is signed in or has a contract. For an agent that lists no models, register a model id to make it selectable.",
    stepAllow: "Allow the AI in the compartment", stepAllowHint: "allow is the broad permission; roles narrow it per role. The first LLM in allow is the default.",
    stepExtension: "Register extension panels such as the desk", stepExtensionHint: "Register the extensions the layouts use; registering puts them in effect. Nothing is run while registering.",
    openStep: "Open",
    allow: "What it may use (allow)", allowHint: "The LLMs and connections this compartment's work may use. Allowing one LLM is enough to start; roles narrow it later.", allowMore: "Others (hosts, ..., comma separated)",
    roles: "Roles", rolesHint: "A role narrows what it may use and write, within allow.", addRole: "Add a role", roleName: "Role name",
    narrowNot: "Do not narrow (as allow)", pick: "Pick", noneAtAll: "None", llms: "LLMs", conns: "Connections", write: "Folders it writes", writeAny: "No limit", writeNone: "Writes nothing",
    writeMore: "Other folders (comma separated)", shell: "Uses a shell", instr: "Instructions file", raw: "Edit the label directly",
    widens: "This change widens what is allowed", widensHint: "Widening is the person's decision: no rule or session can do it. Saving it is recorded in the audit log.", widenSave: "Widen and save",
    narrows: "It only narrows", saved: "Saved", savedOn: "Saved, and in effect", saveOn: "Save and apply", savedWaiting: "Saved. It takes effect when accepted", notSaved: "Not saved", labelSaved: "The label is written (recorded in the audit log)",
    voice: "Speak instead of typing (push to talk)", voiceOn: "Ready: hold 🎙 at the top to record; the text goes into the field you were in (never sent by itself).",
    voiceOff: "Not yet: write [cpt.uses.dictate] in ext/console.toml, or register the transcription program in Settings › Extensions.",
    voiceHow: "How it is registered", forms: "Extensions' settings", noForms: "No settings form is installed", formsHint: "Set an extension's own settings as fields rather than raw TOML. Save and apply puts them in effect.",
    availableForms: "Settings forms you can install", availableFormsHint: "console.form.json files given by the projects on this machine. A form is read as data only; no program runs. Once installed, you can fill it in at once.",
    installForm: "Install this form", formNow: "State", formConflict: "The registration points at something else. Open it directly and check it first.",
    formNotInstalled: "Not installed", formCurrent: "Installed", formUpdate: "Update available", formAssetMissing: "Asset missing",
    setupInstall: "Install the form", setupAllow: "Accept the form", setupFill: "Fill it in and apply", setupAccept: "Accept the settings", setupDone: "These settings are in effect",
    leftTitle: (t, n) => `${t} is not usable yet (${n} step${n === 1 ? "" : "s"} left)`, leftNext: (s) => `Next: ${s}.`, leftGo: "Continue setting it up", quick: "Set it all up", quickHint: "Choose the compartments; the roles and settings they need are prepared together and put in effect.", quickIn: "Compartments to use it in", quickNoAI: "may use no AI yet", quickWill: "What this does", quickForm: "Installs the settings form, or its newer version", quickSettings: (f) => `Writes the settings in ${f}`, quickPanels: (n) => `Registers the panels: ${n}`, quickRole: (c) => `Adds roles to the label of ${c}`, quickRun: "Set up as shown", quickPick: "Choose at least one compartment", quickNone: "There is no compartment to choose. Allow an AI in a compartment's settings first.", quickDone: (t) => `${t} is ready to use`, quickAbsent: (p) => `The program that draws it, ${p}, was not found. The settings can be made, but it is not usable until ${p} is installed beside cpt`, unread: "Cannot be read", unreadHint: "This page only shows, so it cannot read the settings as they are. Open a console that can act to see them.", noEntries: (t) => `“${t}” is empty, so it cannot run yet`, noEntriesHint: (c) => `Add the entries of ${c}, chosen as where it keeps state, or take them off there.`, addThese: "Add these entries", formOld: "There is a newer version of this form", formOldHint: "Update and accept it to use its new fields and guidance. The settings you have do not change.", updateForm: "Update the form",
    setupBlocked: "A change waits for accept, so this cannot be edited yet. Press Accept at the top of this page to go on.",
    backTo: (t) => `← Back to ${t}`, required: "required", notSet: "Not set", fillFirst: "Some required fields are empty", discard: "Discard the draft",
    draftKept: "This draft is not saved. It stays while you open other settings, until this window closes.",
    needRoles: (c) => `${c} does not have the roles this needs`, makeRoles: "Make the roles", makeRolesHint: "These roles are added to the label. Roles already there are not changed.", rolesFirst: "Make the roles to choose them here.",
    roleWrites: (w) => (w.length ? `writes: ${w.join(", ")}` : "writes nothing"), rolesFor: (t) => `Add the roles of ${t}`, rolesForHint: "Check where each may write and whether it has a shell, then save.", rolesThere: "The needed roles are already there",
    needAI: (c) => `${c} may use no AI yet`, needAIHint: "A role runs as an AI. Allow at least one in the compartment's settings.",
    scopeUsed: "A compartment with an entry is included and cannot be taken off.", formsNext: "Settings to fill in after registering",
    rolesMissing: "This form uses roles of the label", rolesMissingHint: "There are no roles yet. Make them in the compartment first.", openCompartments: "Open compartment settings",
    addEntry: "Add", entryName: "Name (letters, digits, - and _)", noEntryChoices: "There is no unused choice to add", badEntryName: "Use letters, digits, - and _ for the name", viewOnly: "View only", viewOnlyHint: "Start cpt-console gui at a terminal to set and accept from here.",
    accept: "Accept", loading: "Loading…", noResults: "Nothing found",
    theme: "Theme", style: "Design", density: "Density", comfortable: "Comfortable", compact: "Compact", accent: "Accent", scale: "Text size",
    behaviour: "Behaviour", locale: "Language", seconds: "Refresh every (s)", start: "Layout shown first", surface: "Extension that answers questions", noSurface: "(none: extensions' questions are answered at the terminal)",
    styleHint: "Kyberion's design style (KDS)", accentHint: "The default (#2f6fed) keeps the style's color",
    extPanels: "Extension panels", extViews: "View scripts", fileHint: "Comments are kept. Checked before it is saved.",
    extSetup: "Extension registration", extSetupHint: "Register the panels your layouts use here. This writes only ext/console.toml; the program is not run while registering. Registering puts it in effect. If another change waits, you are shown it and accept it.",
    extUsedIn: "Used in", extNoUse: "Not used by a layout", extMissing: "Not registered", extWritten: "Written", extActive: "Active", extStatic: "Static panel", extProgram: "Program", pinChanged: "Program changed", pinMissing: "Program missing",
    editRegistration: "Edit this registration", registerThis: "Register this panel", noExtPanels: "No layout uses an extension panel yet",
    panelPresets: "Fill from a program found here", usePreset: "Use these values", manualPreset: "Type it manually",
    panelName: "Panel name", panelTitle: "Title", programPath: "Program (absolute path)", argsLines: "Arguments (one per line)", argsHint: "They are passed directly, not through a shell: write no quotes. An argument containing spaces still goes on one line.", timeoutSec: "Timeout (seconds)",
    replaceExisting: "Replace a registration of the same name", writeRegistration: "Write the registration",
    extCommand: "What runs", extSha: "Pinned as", extParseError: "The registration file cannot be read. Fix it directly or replace the entry here.", extReadError: "The registration file cannot be read",
    voiceRegister: "Push-to-talk registration", voiceRegisterHint: "The program that turns held-down speech into text. It is not run while registering either; it is pinned by sha256.",
    noDesk: "The desk's program (cpt-desk) was not found", noDeskHint: (d) => `Once it is, “Register both desk panels” shows here. Build it in cpt's source as below, put cpt-desk in ${d}, and open this page again. If it is elsewhere, give its absolute path as the program below.`,
    presetDesk: "Desk and threads (desk)", presetDeskChat: "Conversation with the desk (desk-chat)", presetDeskPair: "Register both desk panels", presetDeskPairHint: "Write both registrations as one change. Existing registrations of the same names are replaced with the new pins.", presetVoice: "Voice input (cpt-voice, local)",
    openRawRegistration: "Open the registration file directly",
    advShow: "Advanced",
    progress: (d, t) => `${d} / ${t} done`,
    roleWriteNone: "no writes",
    roleWriteAny: "unrestricted writes",
    roleShellOn: "shell on",
    roleShellOff: "no shell",
    lookPresets: "Quick presets",
    lookPresetsHint: "Apply theme, style, and density in one click",
    presetStd: "Standard clear",
    presetDark: "Dark focus",
    presetCompact: "Compact dense",
  },
};
let L = W.ja;

const STYLES = ["standard", "editorial", "midnight-signal", "graphite-executive", "aurora", "paper-minimal"];
// Sections, in the side bar's groups. Old tab names still open their section.
const SECTIONS = [["home", ""], ["ai", "items"], ["compartments", "items"], ["connectors", "items"], ["devices", "items"], ["look", "items"], ["ext", "advanced"], ["layouts", "advanced"], ["keys", "advanced"], ["operator", "advanced"], ["file", "advanced"]];
const ADV_IDS = new Set(["ext", "layouts", "keys", "operator", "file"]);
const ALIASES = { llms: "ai", compartments2: "compartments" };
// What the search finds, besides the sections' own names.
const FIND = {
  ja: { connectors: "MCP 接続 診断 設定 認証", look: "テーマ デザイン 密度 アクセント 色 文字 言語 更新 間隔 最初", ai: "エージェント モデル エフォート 契約 コンテクスト 窓 モデル", compartments: "allow 役割 ロール シェル 書ける フォルダ ラベル 接続",
    devices: "音声 声 マイク 文字起こし フォーム 拡張の設定", layouts: "レイアウト パネル 列", keys: "キー ショートカット", operator: "運用者 承認 accept toml", file: "console.toml 直接", ext: "拡張 パネル 表示 スクリプト surface" },
  en: { connectors: "MCP setup connections credentials", look: "theme design density accent color text language refresh start", ai: "agent model effort contract context window model", compartments: "allow role shell write folder label connection",
    devices: "voice microphone transcription form extension settings", layouts: "layout panel columns", keys: "keys shortcuts", operator: "operator accept toml", file: "console.toml raw", ext: "extension panel view script surface" },
};
// The palette (app.js) reads the same words, so a section is found by the same terms in
// both places.
export const SETTINGS_SEARCH = FIND;

const TIER_ORDER = ["fast", "balanced", "deep"];

// `keep`: opened from a settings page, so what was typed there stays.
export function openSettingsPage(E, want = "home", arg, keep = false) {
  L = W[E.S.desc?.config.locale === "en" ? "en" : "ja"];
  // The navigation, approval bar and home request the same data in one draw.
  // Share only synchronous reads. Later navigation and edits always recheck.
  const reads = new Map();
  const read = (path) => {
    if (!reads.has(path)) {
      reads.set(path, E.api("GET", path));
      queueMicrotask(() => reads.delete(path));
    }
    return reads.get(path);
  };
  let section = ALIASES[want] || want || "home";
  let showAdv = ADV_IDS.has(section);
  let pendingStatus = null;
  let pendingPerson = false;
  let missingExtCount = 0;
  const body = E.h("div", { class: "settings" });
  const stickyBar = E.h("div", { class: "settings-sticky-accept", hidden: true });
  const paneBody = E.h("div", { class: "settings-pane-body" });
  const leftBar = E.h("div", { class: "settings-left", "aria-live": "polite", hidden: true });
  const pane = E.h("div", { class: "settings-pane" }, stickyBar, leftBar, paneBody);
  const nav = E.h("nav", { class: "settings-nav", "aria-label": E.T.settings });
  const q = E.h("input", { type: "search", class: "kb-input settings-search", placeholder: L.search, "aria-label": L.search });
  // `back` ({section, arg, title}) is where a step on the way was opened from.
  let back = null;
  if (!keep) { drafts.clear(); opened.clear(); }
  const go = (s, a, from = null) => { section = s; arg = a; back = from; if (ADV_IDS.has(s)) showAdv = true; drawNav(); draw(s, a); refreshSticky(false); };
  // `changed`: something was saved or accepted, so what stands is asked again.
  const refreshSticky = (changed = true) => {
    if (changed) standing = null;
    read("/api/operator").then((op) => {
      pendingStatus = op.status;
      pendingPerson = !!op.person;
      const bar = acceptCallout(E, pendingStatus, pendingPerson, () => { refreshSticky(); draw(section, arg); });
      stickyBar.hidden = !bar;
      stickyBar.replaceChildren(...(bar ? [bar] : []));
      drawNav();
      return drawLeft();
    }).catch(() => {
      stickyBar.hidden = true;
      stickyBar.replaceChildren();
    });
  };
  // What was begun and is not usable yet: set up in one go, or the way to its next step. On
  // the forms' own page each form says its steps, so only the first is offered there.
  // Each answer takes cpt several processes: asked once, and again after a change.
  let standing = null;
  const drawLeft = async () => {
    const at = section;
    const none = () => ({});
    const of = JSON.stringify(pendingStatus);
    if (standing?.of !== of) standing = { of, got: Promise.all([read("/api/forms").catch(none), read("/api/forms/available").catch(none), read("/api/extensions").catch(none)]) };
    const [forms, available, exts] = await standing.got;
    if (at !== section) return;
    const items = unfinished({ forms: forms.items, available: available.items, panels: exts.panels, pending: [...pendingFiles(pendingStatus)], drafts: [...drafts.keys()] });
    const ready = pendingPerson && pendingStatus?.accepted !== false;
    const quickOf = (x) => (ready && !(forms.items || []).some((f) => f.form.file === x.file && drafts.has(f.name))
      ? (available.items || []).find((a) => a.settings_file === x.file && canQuick(a)) : null);
    const shown = items.filter((x) => at !== "devices" || quickOf(x));
    leftBar.hidden = !shown.length;
    leftBar.replaceChildren(...shown.map((x) => {
      const quick = quickOf(x);
      const c = E.callout("info", L.leftTitle(said(E, x.title), x.left), quick ? L.quickHint : L.leftNext(x.installed && x.step === "install" ? L.updateForm : L[STEP_WORDS[x.step]]));
      c.append(E.h("div", { class: "row" },
        quick ? E.btn(L.quick, "primary", () => quickSetup(E, quick, () => { refreshSticky(); draw(section, arg); }), { small: true }) : null,
        at === "devices" ? null : E.btn(L.leftGo, quick ? "ghost" : "primary", () => go("devices", { file: x.file }), { small: true })));
      return c;
    }));
  };
  const drawNav = () => {
    const term = q.value.trim().toLowerCase();
    const words = FIND[E.S.desc?.config.locale === "en" ? "en" : "ja"];
    const hit = (id) => {
      if (!term) return true;
      if (E.fuzz) return !!E.fuzz(term, `${L[id]} ${words[id] || ""} ${id}`);
      return L[id].toLowerCase().includes(term) || (words[id] || "").toLowerCase().includes(term) || id.includes(term);
    };
    const groups = [];
    let last = null;
    for (const [id, g] of SECTIONS) {
      if (!hit(id)) continue;
      if (g === "advanced" && !term && !showAdv) {
        if (last !== "advanced") {
          last = "advanced";
          const advWarn = (pendingStatus?.accepted === false ? 1 : 0) + (missingExtCount > 0 ? 1 : 0);
          groups.push(E.h("button", { type: "button", class: "settings-nav-adv", onclick: () => { showAdv = !showAdv; drawNav(); } },
            `▸ ${L.advShow}`, advWarn ? E.h("span", { class: "chip", "data-tone": "warn", text: "!" }) : null));
        }
        continue;
      }
      if (g !== last && g) {
        if (g === "advanced" && !term) {
          groups.push(E.h("button", { type: "button", class: "settings-nav-adv", onclick: () => { showAdv = !showAdv; drawNav(); } }, `▾ ${L.advShow}`));
        } else {
          groups.push(E.h("div", { class: "settings-nav-group", text: L[g] }));
        }
      }
      last = g;
      const chip = id === "home" && pendingStatus?.accepted === false
        ? E.h("span", { class: "chip", "data-tone": "warn", text: "!" })
        : id === "ext" && missingExtCount > 0
          ? E.h("span", { class: "chip", "data-tone": "warn", text: String(missingExtCount) })
          : id === "operator" && pendingStatus?.accepted === false
            ? E.h("span", { class: "chip", "data-tone": "warn", text: "!" })
            : null;
      groups.push(E.h("button", { type: "button", "aria-current": id === section ? "page" : undefined, onclick: () => go(id) }, L[id], chip));
      if (id === "home" && !term) groups.push(E.h("div", { class: "settings-nav-group", text: L.want }), ...kitLinks);
    }
    if (term) groups.push(...kitLinks.filter((b) => b.textContent.toLowerCase().includes(term)));
    nav.replaceChildren(q, ...(groups.length ? groups : [E.h("div", { class: "settings-nav-empty", text: L.noResults })]));
  };
  // The kits, as "what you want to do": filled in when cpt answers.
  let kitLinks = [];
  read(`/api/kits${E.S.compartment ? `?compartment=${encodeURIComponent(E.S.compartment)}` : ""}`).then((r) => {
    kitLinks = (r.items || []).map((k) => E.h("button", { type: "button", class: "settings-nav-kit", "aria-current": section === `kit:${k.kit}` ? "page" : undefined, onclick: () => go(`kit:${k.kit}`) },
      String(k.kit), E.h("span", { class: "chip", "data-tone": k.ready ? "ok" : "warn", text: k.ready ? "✓" : String(k.left) })));
    drawNav();
  }).catch(() => {});
  read("/api/extensions").then((exts) => {
    missingExtCount = (exts.panels || []).filter((p) => p.used_in?.length && p.state !== "active").length;
    drawNav();
  }).catch(() => {});
  q.addEventListener("input", drawNav);
  q.addEventListener("keydown", (e) => { if (e.key === "Enter") { const b = nav.querySelector("button"); if (b) b.click(); } });
  const draw = (s, a) => {
    paneBody.replaceChildren(...(back ? [E.h("div", { class: "row" }, E.btn(L.backTo(back.title), "secondary", () => go(back.section, back.arg), { small: true }))] : []));
    const again = () => { refreshSticky(); draw(s, a); };
    if (s.startsWith("kit:")) return paneBody.append(E.kitPane({ kit: s.slice(4), compartment: E.S.compartment, inSettings: true }));
    const parts = { home, ai, compartments, connectors, devices, look, layouts: () => E.layoutEditor(), keys, operator: () => E.operatorEditor(typeof a === "string" ? a : a?.file), file, ext };
    paneBody.append((parts[s] || home)(E, a, again, go, read));
  };
  body.append(nav, pane);
  drawNav(); draw(section, arg); refreshSticky();
  E.modal(E.T.settings, body, [{ label: E.T.close, result: true }], true);
  setTimeout(() => q.focus(), 0);
}

// ---------------------------------------------------------------- shared bits
const row = (E, label, control, description, stacked) => E.kb("ui:setting-row", { label, description: description || undefined, layout: stacked ? "stacked" : undefined }, control);
const group = (E, title, description, ...rows) => E.kb("ui:settings-group", { title, description: description || undefined }, ...rows.filter((x) => x !== undefined && x !== null && x !== false));
const loading = (E) => E.kb("ui:skeleton", { lines: 4, shape: "card" });
const viewOnly = (E) => E.callout("info", L.viewOnly, L.viewOnlyHint);
const list = (v) => (Array.isArray(v) ? v : String(v || "").split(/[,\n]/)).map((x) => String(x).trim()).filter(Boolean);
// A dynamic choice can carry a clearer label without making that label the stored value.
const choiceOf = (o) => (o && typeof o === "object" ? { value: String(o.value), label: String(o.label || o.value) } : { value: String(o), label: String(o) });
const fmtTokens = (n) => (n == null ? "—" : n >= 1e6 ? `${(n / 1e6).toFixed(1).replace(/\.0$/, "")}M` : n >= 1e3 ? `${Math.round(n / 1e3)}k` : String(n));
// Where a saved change stands: the three states, always beside what was changed.
export function stateChip(E, state) {
  const tone = { draft: "neutral", waiting: "warning", effective: "success" }[state] || "neutral";
  return E.h("span", { class: "state", "data-state": state, title: state === "effective" ? L.nextLaunch : undefined }, E.kb("ui:badge", { label: L[state] || state, tone }));
}
const pendingFiles = (st) => new Set([...(st?.added || []), ...(st?.changed || []), ...(st?.removed || [])]);
const fileState = (st, file) => (st && st.accepted === false && pendingFiles(st).has(file) ? "waiting" : "effective");

function acceptCallout(E, st, person, after) {
  const files = [...pendingFiles(st)];
  if (!st || st.accepted !== false) return null;
  const c = E.callout("warning", `${L.pending} (${files.length})`, L.pendingHint);
  c.append(E.h("details", {}, E.h("summary", { text: said(E, { ja: "対象ファイルを確認", en: "Review affected files" }) }),
    E.h("ul", { class: "settings-pending-files" }, files.map((text) => E.h("li", { text })))));
  if (person) c.append(E.h("div", { class: "row" }, E.btn(L.accept, "primary", async () => {
    await E.doAction({ kind: "person", label: L.accept, argv: ["ext", "accept"], fields: [] });
    if (after) after();
  })));
  return c;
}

// ---------------------------------------------------------------- home
function workGuide(E, L, guide) {
  const hasCompartment = Boolean(guide.compartment);
  const guideTitle = said(E, { ja: "仕事を始める・再開する", en: "Start or resume work" });
  const hint = said(E, {
    ja: "AI なしでも作業を登録できます。区画のフォルダで成果物を作り、cpt work list の次の操作を確認します。AI の認証と実行は別途確認してください。",
    en: "You can start without AI. Create the artifact in the compartment folder and follow cpt work list. Check sign-in and execution separately.",
  });
  const nextJa = {
    root: "空のフォルダに .cpt-root.toml を作り、そこで cpt guide を実行します。",
    create: "管理ルートで区画を作ります。例　cpt new company-a",
    select: "設定を閉じ、サイドバーで作業する区画を選んでから設定を開いてください。",
    allow: "AI を使う場合は cpt llms で接続名を確認し、区画の .label.toml の allow に追加します。",
    program: "cpt agents で確認し、選択したエージェントをインストールするか、allow を変更します。",
    extensions: "cpt ext status で変更を確認し、承認できる場合だけ cpt ext accept を実行します。",
  };
  return guide.error ? E.callout("warning", guideTitle, said(E, { ja: "案内を取得できません。作業する区画の端末で cpt guide を実行してください。", en: "Guidance unavailable. Run cpt guide in your work folder." })) :
    group(E, guideTitle, hasCompartment ? hint : guide.stage === "create" ? L.stepCompartmentHint : null,
      guide.folder && E.h("code", { text: guide.folder }),
      guide.manual && E.h("p", { text: said(E, {
        ja: "再開は cpt work list、新規作成の例は次のとおりです。",
        en: "Resume with cpt work list or open a new work item.",
      }) }),
      guide.manual && E.h("code", { text: guide.manual }),
      guide.problem && E.callout("warning", L.ai, said(E, {
        ja: "接続を確認できません。端末で connections.toml、生成用の拡張設定、区画の allow を確認してください。",
        en: guide.problem,
      })),
      E.h("p", { text: said(E, { ja: nextJa[guide.stage] || guide.next, en: guide.next }) }));
}

// Show declarations only. A focus is a routing condition, never proof of delivery.
export function inputFlow(E, flow, go, again) {
  const tx = (ja, en) => said(E, { ja, en });
  const advice = {
    "create-personal": "機器を使う場合は、区画の新規作成で「本人用」を選びます。端末では cpt new self --personal を実行します。",
    "inactive-personal": "利用停止中の区画に本人用の指定が残っています。新規作成の前に区画の状態を確認してください。",
    "review-personal": "既存の self の用途を確認し、本人用にする場合だけ .label.toml の先頭に personal = true を設定します。",
    "add-device": "cpt device list で機器を確認し、本人用の区画に手動の入力元を設定します。",
    inspect: "取り込み前に cpt device status と cpt intake status で確認します。",
    conflict: "本人用の区画が複数あります。ラベルを確認して1つに絞ってください。",
  };
  const code = (text) => E.h("code", { text });
  const personal = flow.personal.join(", ") || "—";
  const until = flow.focus_until ? new Date(flow.focus_until * 1000) : null;
  const expired = until && until.getTime() <= Date.now();
  const focus = expired ? null : flow.focus;
  const row = (s) => {
    const path = [s.from || s.device || s.kind, s.compartment + "/" + s.source];
    const recipes = s.recipes.map((n) => n + (s.manual_recipes.includes(n) ? tx("（手動）", " (manual)") : ""));
    path.push(recipes.join(", ") || tx("受信箱", "inbox"));
    if (s.recipes_truncated) path.push("…");
    let note = "";
    if (s.uses_focus) {
      if (!focus) note = tx("作業先の指定なし", "No focus selected");
      else if (s.focus_receiver === null) note = tx("受け取り設定なし　", "No matching receiver in ") + focus;
      else if (s.focus_receiver) note = tx("受け取り設定あり　", "Matching receiver in ") + focus + "/" + s.focus_receiver;
      else note = tx("作業先を参照", "Uses focus");
    }
    return E.h("p", {}, code(path.join(" → ")), note && E.h("small", { text: " · " + note }));
  };
  const blocked = ["inactive-personal", "conflict", "review-personal"].includes(flow.stage);
  const example = flow.personal[0] || "self";
  const target = [focus, E.S.compartment, "team", "work"].find((id) => id && id !== example && id !== "common");
  const more = flow.sources.length - 6;
  return group(E, tx("入力から仕事まで", "From input to work"),
    tx("設定上の経路です。実際の到着先は取り込み後に確認してください。", "Declared routes. Check where the item landed after capture."),
    E.h("p", { text: tx("本人用 ", "Personal ") + personal + tx("　現在の作業先 ", " · Focus ") + (focus || "—") +
      (until ? tx("　期限 ", " · Expires ") + until.toLocaleString(tx("ja-JP", "en-US")) : "") }),
    again && E.btn(tx("経路を再確認", "Refresh routes"), "ghost", again),
    E.h("p", { text: tx(advice[flow.stage] || flow.next, flow.next) }),
    ...flow.sources.slice(0, 6).map(row),
    more > 0 && E.kb("ui:disclosure", { summary: tx("ほかの入力元 " + more + " 件", more + " more sources") }, ...flow.sources.slice(6).map(row)),
    flow.truncated && E.h("p", { text: tx("入力元は先頭64件を表示。続きは cpt intake status で確認します。", "First 64 shown. Run cpt intake status for all sources.") }),
    flow.sources.some((s) => s.recipes_truncated) && E.h("p", { text: tx("レシピは入力元ごとに最大16件。全件は cpt intake status で確認します。", "Up to 16 recipes per source. Run cpt intake status for all recipes.") }),
    flow.sources.some((s) => s.manual_recipes.length) && E.h("p", { text: tx("手動の仕事を AI に渡すには実行役を指定します。", "Choose a role to run manual work with AI.") + " cpt work run --compartment <name> --role <role> <id>" }),
    E.h("div", { class: "row" }, E.btn(L.compartments, "secondary", () => go("compartments")), E.btn(L.devices, "secondary", () => go("devices"))),
    !blocked && E.kb("ui:disclosure", { summary: tx("初回の設定例と確認手順", "First setup and checks") },
      E.h("p", { text: tx("手動録音の例です。先に両方の区画を用意し、既存の設定と名前が重ならないようにします。", "Manual recording example. Create both compartments first and avoid existing source and recipe names.") }),
      E.h("pre", { text: `# ${example}/.label.toml\n[intake.mic]\nkind = "device"\ndevice = "microphone"\nseconds = 5` }),
      E.h("pre", { text: `# ${target}/.label.toml\n[intake.voice]\nkind = "routed"\nfrom = "${example}/mic"\n[recipe.notes]\non = ["voice"]\ngoal = "Summarize {path}"\nartifact = ["work/notes/{sid}.md"]` }),
      E.h("p", { text: tx("機器、作業先、受け取り設定を確認します。", "Check the device, focus and receiver.") }),
      E.h("pre", { text: `cpt device list\ncpt focus ${target} --for 30m\ncpt device status\ncpt intake status` }),
      E.h("p", { text: tx("録音の同意を得た後にだけ次を実行します。", "Only run this after obtaining consent to record.") }),
      code("cpt device capture mic"),
      E.h("p", { text: tx("作業先を解除して到着先を確認します。この例では手動で仕事を進めます。", "Clear focus and check delivery. This example opens manual work.") }),
      E.h("pre", { text: `cpt focus --clear\ncpt work list --compartment ${target}` }),
      E.h("p", { text: tx("成果物の提出後に内容と履歴を確認します。", "After delivery, inspect the artifact and audit log.") }),
      E.h("pre", { text: `cpt work review --compartment ${target} <id>\ncpt audit verify` })));
}

function home(E, _a, again, go, read) {
  const first = E.h("div", { "aria-live": "polite" }, loading(E));
  const rest = E.h("div", { class: "settings-pane-body" }, loading(E));
  const wrap = E.h("div", { class: "settings-pane-body" }, first, rest);
  const comp = E.S.compartment;
  // The manual path must not wait for model discovery or per-kit checks.
  const guidance = comp === "common" ? Promise.resolve({ stage: "select", next: "Select a work compartment in the sidebar." })
    : read(`/api/guide${comp ? `?compartment=${encodeURIComponent(comp)}` : ""}`).catch(() => ({ error: true }));
  guidance.then((guide) => first.replaceChildren(workGuide(E, L, guide), ...(guide.input_flow ? [inputFlow(E, guide.input_flow, go, again)] : [])));
  Promise.all([
    read(`/api/kits${comp ? `?compartment=${encodeURIComponent(comp)}` : ""}`).catch((e) => ({ error: e.message })),
    read("/api/operator").catch((e) => ({ error: e.message })),
    read("/api/llms").catch((e) => ({ error: e.message })),
    guidance,
    read("/api/extensions").catch((e) => ({ error: e.message })),
  ]).then(([kits, op, llms, guide, exts]) => {
    const items = kits.items || [];
    // Windows' home: a few cards, each straight to its page.
    const cards = items.slice(0, 4).map((k) => E.h("button", { type: "button", class: "home-card", onclick: () => go(`kit:${k.kit}`) },
      E.h("strong", { text: String(k.kit) }),
      E.h("span", { class: "home-card-desc", text: String(k.description || "").split(/[.。:]/)[0] }),
      E.kb("ui:badge", { label: k.ready ? L.ready : L.left(k.left), tone: k.ready ? "success" : "warning" })));
    const kitGroup = group(E, L.kitsTitle, comp ? `${L.compartment}: ${comp}` : null,
      kits.error ? E.callout("warning", L.kitsTitle, said(E, { ja: "キット一覧を取得できません。", en: "Kit list unavailable." })) : items.length ? E.h("div", { class: "home-cards" }, cards, items.length > 4 ? E.btn(L.openKits, "ghost", () => { E.$("modal").close(); E.openKits(); }) : null)
        : E.kb("ui:empty-state", { title: L.noKits, description: L.noKitsHint }));
    const pending = op.error ? E.callout("warning", L.pending, said(E, { ja: "承認状況を取得できません。", en: "Approval status unavailable." })) : null;
    const checks = [];
    if (llms.error || exts.error || guide.error || guide.problem || op.error || kits.error) {
      checks.push({ title: said(E, { ja: "一部の確認が完了していません。設定を確認して再度開いてください。", en: "Some checks failed. Review your settings and reopen this page." }), tone: "warning" });
    }
    for (const d of llms.detected || []) {
      if (d.defined_in_connections) continue;
      if (!d.found.usable_by_cpt_run) checks.push({ title: d.found.name, meta: L.needsLogin, tone: "warning" });
      else if (d.found.connection) checks.push({ title: d.found.name, meta: L.notInConn, tone: "info" });
    }
    for (const p of E.S.desc.problems || []) checks.push({ title: String(p), tone: "danger" });
    // The first-run order, with what is already done checked from cpt's answers rather than
    // remembered by this page.
    // Evaluate the default connection in the selected compartment, never a union
    // of one compartment's permission and another agent's installation.
    const hasCompartment = Boolean(guide.compartment);
    const chosen = guide.allowed_llms?.[0];
    const hasAllowedAI = Boolean(chosen);
    const hasUsableAI = chosen?.program_found === true;
    const neededExt = [...new Set(Object.values(E.S.desc.config.layout || {}).flatMap((l) => l.panel || []).map((p) => p.use).filter((u) => String(u).startsWith("ext:")).map((u) => u.slice(4)))];
    const extStates = Object.fromEntries((exts.panels || []).map((p) => [p.name, p.state]));
    const hasExtensions = !exts.error && guide.extensions_accepted === true && neededExt.every((n) => extStates[n] === "active");
    const step = (done, title, hint, target) => E.h("div", { class: "start-step", "data-done": String(done) },
      E.kb("ui:badge", { label: done ? "✓" : "!", tone: done ? "success" : "warning" }),
      E.h("div", { class: "start-step-copy" }, E.h("strong", { text: title }), E.h("span", { text: hint })),
      E.btn(L.openStep, "ghost", () => go(target), { small: true }));
    const doneCount = [hasCompartment, hasUsableAI, hasAllowedAI, hasExtensions].filter(Boolean).length;
    const startGroup = guide.error || guide.stage === "select" || (hasCompartment && hasUsableAI && hasAllowedAI && hasExtensions) ? null : group(E, `${L.startHere} (${L.progress(doneCount, 4)})`, L.startHereHint,
      E.h("div", { class: "start-steps" },
        step(hasCompartment, L.stepCompartment, L.stepCompartmentHint, "compartments"),
        step(hasAllowedAI, L.stepAllow, L.stepAllowHint, "compartments"),
        step(hasUsableAI, L.stepAI, L.stepAIHint, "ai"),
        step(hasExtensions, L.stepExtension, L.stepExtensionHint, "ext")));
    rest.replaceChildren(
      ...[startGroup,
      kitGroup,
      // What waits is said once, at the top of the settings.
      pending || op.status?.accepted !== false ? group(E, L.pending, null, pending || E.kb("ui:text", { text: L.nothingPending, variant: "muted" })) : null,
      group(E, L.checks, null, checks.length ? E.h("ul", { class: "checks-list" }, checks.map((c) => E.h("li", { "data-tone": c.tone }, E.h("strong", { text: c.title }), c.meta ? E.h("span", { text: c.meta }) : null,
        c.meta ? E.btn(L.ai, "ghost", () => go("ai"), { small: true }) : null))) : E.kb("ui:text", { text: L.allGood, variant: "muted" }))].filter(Boolean));
  });
  return wrap;
}

// ---------------------------------------------------------------- AI: agents, contracts, models
// Choosing a model: the tier first, then the id; an id the adapter does not list is typed.
function modelPicker(E, agent, current, disabled) {
  const models = (agent?.models || []).slice().sort((a, b) => TIER_ORDER.indexOf(a.tier) - TIER_ORDER.indexOf(b.tier));
  const tiers = TIER_ORDER.filter((t) => models.some((m) => m.tier === t));
  const known = models.some((m) => m.model === current);
  let tier = (models.find((m) => m.model === current) || {}).tier || "";
  let value = current || "";
  let other = !!current && !known;
  const box = E.h("div", { class: "picker" });
  const draw = () => {
    const shown = models.filter((m) => !tier || m.tier === tier);
    const options = [{ value: "", label: L.unset }, ...shown.map((m) => ({ value: m.model, label: `${m.model}${m.context ? `  · ${fmtTokens(m.context)}` : ""}` })), { value: "\u0000other", label: L.other }];
    const sel = E.field("ui:select", { label: L.model, hide_label: true, value: other ? "\u0000other" : value, options, disabled }, (v) => {
      if (v === "\u0000other") { other = true; } else { other = false; value = v; }
      draw();
    });
    const typed = other ? E.field("ui:text-field", { label: L.otherId, value: known ? "" : value, disabled, placeholder: "model-id" }, (v) => { value = v; }) : null;
    const seg = tiers.length > 1 ? E.field("ui:segmented", { label: L.tier, hide_label: true, value: tier, options: [{ value: "", label: L.allTiers }, ...tiers.map((t) => ({ value: t, label: L[t] }))], disabled }, (v) => { tier = v; draw(); }) : null;
    box.replaceChildren(...[seg?.el, sel.el, typed?.el, models.length ? null : E.kb("ui:text", { text: L.noModels, variant: "caption" })].filter(Boolean));
  };
  draw();
  return { el: box, get: () => String(value || "").trim() };
}

// The models a contract may use: none chosen is "any", as cpt reads it.
function allowedPicker(E, agent, current, disabled) {
  const models = agent?.models || [];
  const chosen = new Set(current || []);
  const extra = (current || []).filter((m) => !models.some((x) => x.model === m));
  let any = !(current && current.length);
  const box = E.h("div", { class: "picker" });
  const draw = () => {
    const sw = E.field("ui:switch", { label: L.noLimit, value: any, disabled }, (v) => { any = !!v; draw(); });
    const checks = any ? null : E.h("div", { class: "checks" }, models.map((m) => E.field("ui:checkbox", { label: `${m.model}${m.tier ? ` (${L[m.tier]})` : ""}`, value: chosen.has(m.model), disabled }, (on) => { on ? chosen.add(m.model) : chosen.delete(m.model); }).el));
    const more = any ? null : E.field("ui:text-field", { label: L.otherIds, value: extra.join(", "), disabled }, (v) => { extra.splice(0, extra.length, ...list(v)); });
    box.replaceChildren(...[sw.el, checks, more?.el].filter(Boolean));
  };
  draw();
  return { el: box, get: () => (any ? [] : [...new Set([...[...chosen].filter((m) => models.some((x) => x.model === m)), ...extra])]) };
}

function effortPicker(E, agent, current, disabled) {
  const efforts = agent?.efforts || [];
  if (!efforts.length) return { el: E.kb("ui:text", { text: L.noEffort, variant: "caption" }), get: () => "" };
  const f = E.field(efforts.length + 1 <= 6 ? "ui:segmented" : "ui:select", { label: L.effort, hide_label: true, value: current || "", options: [{ value: "", label: L.unset }, ...efforts.map((e) => ({ value: e, label: e }))], disabled });
  return { el: f.el, get: () => f.get() };
}

function ai(E, _a, again) {
  const wrap = E.h("div", {}, loading(E));
  E.api("GET", "/api/llms").then((r) => {
    const ro = !r.person;
    const agents = r.agents?.items || [];
    const agentOf = (name) => agents.find((a) => a.name === name);
    const conns = (r.connections || []).filter((x) => x.kind === "llm");
    const st = r.status;
    const connState = () => fileState(st, "connections.toml");
    const save = (body, chipBox) => E.saveSetting("PUT", "/api/llms", body, async () => {
      chipBox?.replaceChildren(stateChip(E, "waiting"));
      setTimeout(again, 600);
    });
    // One contract: a row that opens (Fluent's SettingsExpander).
    const contract = (x) => {
      const a = agentOf(x.agent);
      const m = modelPicker(E, a, x.model, ro);
      const al = allowedPicker(E, a, x.models, ro);
      const ef = effortPicker(E, a, x.effort, ro);
      const chip = E.h("span", {}, stateChip(E, connState()));
      const tierOf = (a?.models || []).find((y) => y.model === x.model)?.tier;
      const summary = `${x.name} — ${a?.display || x.agent} · ${tierOf ? `${L[tierOf]} · ` : ""}${x.model || L.unset}${x.effort ? ` · ${x.effort}` : ""}`;
      return E.h("div", { class: "expander" }, E.kb("ui:disclosure", { summary },
        row(E, L.model, m.el, null, true), row(E, L.allowed, al.el, null, true), row(E, L.effort, ef.el),
        E.h("div", { class: "row end" }, chip,
          E.btn(L.remove, "ghost", () => confirm(`${L.remove}: ${x.name}?`) && save({ name: x.name, remove: true }, chip), { disabled: ro }),
          E.btn(L.save, "primary", () => save({ name: x.name, model: m.get(), models: al.get(), effort: ef.get() }, chip), { disabled: ro }))));
    };
    // A new contract: the agent first; its models and efforts follow it.
    const fresh = E.h("div", {});
    const drawFresh = (agentName) => {
      const a = agentOf(agentName) || agents[0];
      const name = E.field("ui:text-field", { label: L.name, placeholder: `${a?.name || "llm"}-default`, required: true, disabled: ro });
      const pick = E.field("ui:select", { label: L.agent, value: a?.name, options: agents.map((x) => ({ value: x.name, label: x.display })), disabled: ro }, (v) => drawFresh(v));
      const m = modelPicker(E, a, "", ro);
      const ef = effortPicker(E, a, "", ro);
      const chip = E.h("span", {});
      fresh.replaceChildren(E.kb("ui:disclosure", { summary: `＋ ${L.newContract}` }, pick.el, name.el, row(E, L.model, m.el, null, true), row(E, L.effort, ef.el),
        E.h("div", { class: "row end" }, chip, E.btn(L.save, "primary", () => save({ name: name.get(), agent: a?.name, model: m.get(), effort: ef.get() }, chip), { disabled: ro }))));
      fresh.querySelector("details")?.setAttribute("open", "");
    };
    drawFresh(agents[0]?.name);
    fresh.querySelector("details")?.removeAttribute("open");
    // What this machine has (cpt llms).
    const machine = E.h("ul", { class: "checks-list" }, (r.detected || []).map((d) => E.h("li", { "data-tone": d.defined_in_connections ? "ok" : d.found.usable_by_cpt_run ? "info" : "warning" },
      E.h("strong", { text: d.found.name }), E.h("span", { class: "mono", text: d.found.detail || "" }),
      d.defined_in_connections ? E.badgeEl(L.defined, "success")
        : d.found.connection ? E.btn(L.addConn, "secondary", () => save({ add: d.found.connection }), { small: true, disabled: ro })
          : d.found.usable_by_cpt_run ? E.btn(L.makeContract, "secondary", () => { drawFresh(d.found.allow_name); fresh.scrollIntoView({ block: "nearest" }); }, { small: true, disabled: ro })
            : E.badgeEl(L.needsLogin, "warning"))));
    // The windows, for whoever needs them.
    const windows = (r.models?.set || []).map((m) => ({ ...m, mine: true })).concat((r.models?.builtin || []).map((m) => ({ ...m, mine: false })));
    const wTable = E.kb("ui:table", { columns: [{ key: "model", label: L.modelId, mono: true }, { key: "agent", label: L.agent }, { key: "tier", label: L.tier }, { key: "context", label: L.context, align: "end" }, { key: "output", label: L.output, align: "end" }, { key: "x", label: "", align: "end" }],
      rows: windows.map((m) => ({ model: m.model, agent: m.agent || "", tier: m.tier ? (L[m.tier] || m.tier) : "", context: fmtTokens(m.context), output: fmtTokens(m.output), x: "" })) });
    wTable.querySelectorAll("tbody tr").forEach((tr, i) => {
      const m = windows[i]; const td = tr.lastElementChild; if (!m || !td) return;
      td.replaceChildren(m.mine ? E.btn(L.remove, "ghost", () => E.saveSetting("PUT", "/api/models", { model: m.model, remove: true }, again), { small: true, disabled: ro }) : E.badgeEl(L.builtin, "neutral"));
    });
    const tierNames = r.agents?.tiers || TIER_ORDER;
    const wAgent = E.field("ui:select", { label: L.agent, value: "", options: [{ value: "", label: L.unset }, ...agents.map((x) => ({ value: x.name, label: x.display }))], disabled: ro });
    const wModel = E.field("ui:text-field", { label: L.modelId, disabled: ro, placeholder: "model-id" });
    const wTier = E.field("ui:select", { label: L.tier, value: "", options: [{ value: "", label: L.unset }, ...tierNames.map((t) => ({ value: t, label: L[t] || t }))], disabled: ro });
    const wCtx = E.field("ui:text-field", { label: L.context, placeholder: "1000000", disabled: ro });
    const wOut = E.field("ui:text-field", { label: L.output, placeholder: "128000", disabled: ro });
    const builtins = conns.filter((x) => x.builtin).map((x) => x.name);
    wrap.replaceChildren(
      ...[ro ? viewOnly(E) : null, r.error ? E.callout("danger", r.error) : null].filter(Boolean),
      group(E, L.machine, null, machine),
      group(E, L.contracts, [L.contractsHint, builtins.length ? `${L.builtinNote}: ${builtins.join(", ")}` : ""].filter(Boolean).join("\n"),
        E.h("div", { class: "cards" }, conns.filter((x) => !x.builtin).map(contract)), fresh),
      E.kb("ui:disclosure", { summary: L.windows }, E.kb("ui:text", { text: L.windowsHint, variant: "caption" }), wTable,
        group(E, L.addModel, L.addModelHint,
          E.h("div", { class: "row fields" }, wAgent.el, wModel.el, wTier.el, wCtx.el, wOut.el,
            E.btn(L.save, "primary", () => {
              if (!wAgent.get() && !wCtx.get()) return E.toast(L.modelNeeds, "bad");
              return E.saveSetting("PUT", "/api/models", { model: wModel.get(), agent: wAgent.get(), tier: wTier.get(), context: wCtx.get(), output: wOut.get() }, again);
            }, { disabled: ro })))));
  }).catch((e) => wrap.replaceChildren(E.callout("danger", e.message)));
  return wrap;
}

// ---------------------------------------------------------------- compartments: allow and roles
// "Do not narrow" (absent), "pick" (some), "none" (empty): three choices, never a blank field
// that means one of them.
function scopePicker(E, label, options, current, disabled, words = [L.narrowNot, L.pick, L.noneAtAll]) {
  let mode = current == null ? "any" : current.length ? "some" : "none";
  const chosen = new Set(current || []);
  const extra = (current || []).filter((x) => !options.includes(x));
  const box = E.h("div", { class: "picker" });
  const draw = () => {
    const seg = E.field("ui:segmented", { label, hide_label: true, value: mode, options: [{ value: "any", label: words[0] }, { value: "some", label: words[1] }, { value: "none", label: words[2] }], disabled }, (v) => { mode = v; draw(); });
    const checks = mode === "some" ? E.h("div", { class: "checks" }, options.map((n) => E.field("ui:checkbox", { label: n, value: chosen.has(n), disabled }, (on) => { on ? chosen.add(n) : chosen.delete(n); }).el)) : null;
    box.replaceChildren(...[seg.el, checks].filter(Boolean));
    box.dataset.extra = extra.join(",");
  };
  draw();
  return { el: box, get: () => (mode === "any" ? null : mode === "none" ? [] : [...chosen, ...extra]) };
}


// Compartment creation goes through cpt (`POST /api/compartments` → cpt new): the console
// does not write the managed tree itself.
function compartmentCreator(E, ro, again, open) {
  const name = E.field("ui:text-field", { label: L.compartmentName, required: true, disabled: ro });
  const until = E.pickField("date", { label: L.until, disabled: ro });
  const grace = E.field("ui:text-field", { label: L.grace, placeholder: "3d", disabled: ro });
  const end = E.field("ui:select", { label: L.end, value: "", options: [{ value: "", label: L.unset }, { value: "stop", label: L.endStop }, { value: "close", label: L.endClose }], disabled: ro });
  const msg = E.h("div", {});
  const personal = E.field("ui:checkbox", { label: said(E, { ja: "本人用（ツリーに1つ。機器は別途設定）", en: "Personal (one per tree, devices configured separately)" }), disabled: ro, value: false });
  const create = E.btn(L.create, "primary", async () => {
    const body = { name: name.get(), until: until.get(), grace: grace.get(), end: end.get() };
    if (personal.get() === true) body.personal = true;
    if (!body.name) return E.toast(`${L.compartmentName}: ${E.T.required}`, "bad");
    try {
      const r = await E.api("POST", "/api/compartments", body);
      if (!r.saved) return msg.replaceChildren(E.callout("danger", L.notSaved, (r.problems || []).join("\n")));
      E.toast(L.created);
      E.S.compartment = body.name;
      await E.reload();
      again();
    } catch (e) { msg.replaceChildren(E.callout("danger", e.message)); }
  }, { disabled: ro });
  const dis = E.kb("ui:disclosure", { summary: `＋ ${L.newCompartment}` },
    E.kb("ui:text", { text: L.newCompartmentHint, variant: "caption" }),
    E.h("div", { class: "row fields" }, name.el, until.el, grace.el, end.el), personal.el,
    msg,
    E.h("div", { class: "row end" }, create));
  if (open) (dis.matches("details") ? dis : dis.querySelector("details"))?.setAttribute("open", "");
  return dis;
}

// Ask CPT for a fresh preview. Never derive grants from checkbox state alone.
function connectors(E, arg, again, go) {
  const ja = L === W.ja;
  const tx = (a, b) => ja ? a : b;
  const issues = {
    not_registered: tx("未登録", "Not registered"), not_allowed: tx("未許可", "Not allowed"),
    review_source: tx("手動確認が必要です。cpt connectors detect で確認してください", "Review with cpt connectors detect"),
    missing_secrets: tx("認証情報が不足", "Missing credentials"), personal_only: tx("本人用のみ", "Personal only"),
    missing_agent: tx("エージェントの許可が必要", "Agent permission needed"), missing_program: tx("実行ファイルが見つかりません", "Program not found"),
    disconnected: tx("再認証が必要", "Reconnect"), check_sign_in: tx("サインインを確認", "Check sign-in"),
    source_differs: tx("検出した設定と異なるため登録済みの定義を使用", "Using existing definition, detected settings differ"),
    review_tools: tx("reads・effects の設定を確認", "Review reads and effects"),
    not_connector: tx("接続定義を確認", "Check definition")
  };
  // What a connector starts or reaches, and the names (never values) it is given: cpt's reading.
  const runs = (item) => [[item.target, ...item.args].filter(Boolean).join(" "),
    [...item.env, ...item.headers].length ? tx("渡す名前", "Given") + ": " + [...item.env, ...item.headers].join(", ") : null];
  const wrap = E.h("div", {}, loading(E));
  E.api("GET", "/api/labels").then((labels) => {
    if (!labels.person) return wrap.replaceChildren(viewOnly(E));
    const options = labels.items.filter(x => !x.error && x.compartment !== "common").map(x => ({ label: x.compartment, value: x.compartment }));
    if (!options.length) return wrap.replaceChildren(E.emptyEl());
    const id = [arg, E.S.compartment].find(x => options.some(o => o.value === x)) || options[0].value;
    const api = (action, data = {}) => E.api("POST", "/api/connector-setup", { action, compartment: id, ...data });
    const list = E.h("div");
    let serial = 0;
    let asking = false;
    const secretWindow = () => E.btn(tx("入力窓で登録", "Open the entry window"), "primary", async () => {
      if (asking) return E.toast(tx("入力窓はすでに開いています", "The entry window is already open"));
      asking = true;
      E.toast(tx("この機械に入力窓を開きます", "Opening a window on this machine"));
      try {
        const r = await E.api("POST", "/api/secret-setup", { compartment: id });
        const said = [r.cancelled ? tx("中止しました", "Cancelled") : null,
          r.stored.length ? tx("登録", "Stored") + ": " + r.stored.join(", ") : null,
          r.missing.length ? tx("未登録", "Still missing") + ": " + r.missing.join(", ") : null].filter(Boolean);
        E.toast(said.join(" · ") || L.saved, r.missing.length ? "bad" : undefined);
      } catch (e) { E.toast(e.message, "bad"); }
      asking = false;
      load(false);
    });
    // What only the person can do, in order: get each credential at its service, type it
    // where neither this page nor an AI sees it, and check again.
    const secretCard = (missing) => {
      const where = (m) => {
        const help = m.help || {};
        return E.h("li", {}, E.h("strong", { text: m.name }), " · " + tx("使う接続", "Used by") + ": " + m.used_by.join(", "),
          help.note ? E.h("p", { text: help.note }) : null,
          help.url?.startsWith("https://") ? E.h("p", {}, E.h("a", { href: help.url, target: "_blank", rel: "noopener noreferrer", text: tx(`${help.host} を開く`, `Open ${help.host}`) })) : null,
          m.help_waits ? E.h("p", { text: tx("取得先の案内は、設定の変更を承認すると出ます（cpt ext status で確認）", "Where to get it is shown once the settings change is accepted (see cpt ext status)") }) : null,
          !m.help && !m.help_waits ? E.h("p", { text: tx("サービスの管理画面で発行してください", "Create it on the service's own page") }) : null);
      };
      return E.h("section", { "aria-label": tx("認証情報の登録手順", "Steps to set credentials") },
        E.callout("info", tx("認証情報が不足しています", "Credentials are missing"),
          tx("次の手順は本人が行います。値はこの画面にもAIにも渡りません。", "These steps are yours. Neither this page nor an AI receives the values.")),
        E.h("ol", { class: "key-steps" },
          E.h("li", {}, tx("認証情報を用意する", "Get the credentials"), E.h("ul", {}, ...missing.map(where))),
          E.h("li", {}, tx("この機械の入力窓か端末に入力する", "Type them in this machine's window or a terminal"),
            E.h("div", { class: "row" }, secretWindow(),
              E.btn(tx("端末で登録", "Use the terminal"), "secondary",
                () => E.doAction({ kind: "terminal", label: tx("端末で認証情報を登録", "Set credentials at the terminal"), argv: ["secret", "setup", id] })))),
          E.h("li", {}, tx("登録できたか確かめる（サービスが受け付けるかは、接続を使うときに分かります）", "Check they are stored (whether the service takes them shows when the connection is used)"),
            E.h("div", { class: "row" }, E.btn(tx("再診断", "Refresh"), "secondary", () => load(false))))));
    };
    const load = async (hosted) => {
      const current = ++serial;
      list.replaceChildren(loading(E));
      try {
        const report = await api("doctor", { hosted });
        if (current !== serial) return;
        const chosen = new Set();
        const change = async (action, names) => {
          if (!names.length || names.length > 32) return E.toast(tx("1〜32件選択してください", "Select 1–32 connectors"), "bad");
          try {
            const preview = await api(action, { names });
            if (!preview.plan || current !== serial) return;
            const details = [[tx("共有設定に登録", "Register globally"), preview.register],
              [tx("許可", "Allow"), preview.allow], [tx("許可を解除", "Revoke"), preview.revoke]]
              .filter(([, values]) => values.length).map(([key, values]) => E.h("p", { text: key + " · " + values.join(", ") }));
            if (!details.length) return E.toast(tx("変更はありません", "No changes"));
            for (const item of preview.items) {
              const lines = [...runs(item), ...item.issues.map(code => issues[code] || code), item.missing_agent, ...item.missing_secrets].filter(Boolean);
              if (lines.length) details.push(E.h("p", { text: [item.name, ...lines].join(" · ") }));
            }
            details.push(E.callout("info", tx("認証情報はコピーしません。変更後に設定の承認やサインインが必要な場合があります。", "Credentials stay in place. Review pending settings and sign in if needed.")));
            const yes = await E.modalStack(L.connectors + " · " + id, details, () => true,
              { label: tx("反映する", "Apply"), variant: "danger" });
            if (!yes || current !== serial) return;
            const result = await api(action, { names, plan: preview.plan });
            if (!result.applied) throw new Error(L.notSaved);
            E.toast(result.accepted ? L.saved : L.savedWaiting);
            await E.reload();
            go("connectors", id);
          } catch (e) { E.toast(e.message, "bad"); }
        };
        const rows = report.items.map(item => {
          const description = [item.source, item.transport, ...runs(item), item.connected === true ? tx("接続済み", "Connected") : null,
            ...item.issues.map(code => issues[code] || code), item.missing_agent, ...item.missing_secrets].filter(Boolean).join(" · ");
          const control = item.allowed && item.exact && item.selectable && !item.import
            ? E.btn(tx("解除を確認", "Review removal"), "ghost", () => change("remove", [item.name]))
            : E.field("ui:checkbox", { label: item.name, hide_label: true, disabled: !item.selectable || (item.allowed && !item.import), value: item.allowed && !item.import },
                on => on ? chosen.add(item.name) : chosen.delete(item.name)).el;
          return row(E, item.name, control, description);
        });
        const notes = Object.entries(report.providers).map(([provider, status]) => E.h("p", { text: provider + " · " +
          ({ sign_in: tx("サインインが必要", "Sign in"), listed: tx("一覧を取得", "Listed"), unavailable: tx("取得できません", "Unavailable") })[status] }));
        if (report.missing_secrets?.length) notes.push(secretCard(report.missing_secrets));
        list.replaceChildren(...notes, ...(rows.length ? rows : [E.emptyEl()]),
          E.btn(tx("選択した接続を確認", "Review selection"), "primary", () => change("setup", [...chosen])));
      } catch (e) { if (current === serial) list.replaceChildren(E.callout("danger", e.message)); }
    };
    wrap.replaceChildren(group(E, L.connectors, tx("ローカル MCP は起動せず設定を診断します。サインイン先への問い合わせは任意です。", "Local checks do not start MCP servers. Query signed-in apps separately."),
      E.field("ui:select", { label: L.compartment, options, value: id }, v => go("connectors", v)).el,
      E.h("div", { class: "row" }, E.btn(tx("再診断", "Refresh"), "secondary", () => load(false)),
        E.btn(tx("サインイン先も確認", "Include signed-in apps"), "secondary", () => load(true))), list));
    load(false);
  }).catch(e => wrap.replaceChildren(E.callout("danger", e.message)));
  return wrap;
}

function compartments(E, want, again) {
  const wrap = E.h("div", {}, loading(E));
  Promise.all([E.api("GET", "/api/labels"), E.api("GET", "/api/forms").catch(() => ({})), E.api("GET", "/api/forms/available").catch(() => ({}))]).then(([r, installed, available]) => {
    const ro = !r.person;
    // The roles the projects' forms say their programs need, one offer per settings file.
    const offers = new Map([...(available.items || []).map((f) => [f.settings_file, f]), ...(installed.items || []).map((f) => [f.form.file, f.form])].filter(([, f]) => f.roles?.length));
    const items = r.items || [];
    const kinds = Object.fromEntries((r.names || []).map((n) => [n.name, n.kind]));
    let cur = items.find((l) => l.compartment === want) || items.find((l) => l.compartment === E.S.compartment) || items.find((l) => l.compartment !== "common") || items[0];
    const draw = () => {
      const l = cur;
      const creator = compartmentCreator(E, ro, again, !items.some((x) => x.compartment !== "common"));
      if (!l) return wrap.replaceChildren(...[ro ? viewOnly(E) : null].filter(Boolean), creator, E.emptyEl());
      const info = l.label || {};
      const allow = new Set(info.allow || []);
      const pick = E.field("ui:select", { label: L.compartment, value: l.compartment, options: items.map((x) => ({ value: x.compartment, label: x.compartment })), help: l.file }, (v) => { cur = items.find((x) => x.compartment === v); draw(); });
      const allowBox = E.h("div", { class: "checks" }, [...new Set([...(r.names || []).map((n) => n.name), ...allow])].map((n) => E.field("ui:checkbox", { label: `${n}${kinds[n] ? ` · ${kinds[n]}` : ""}`, value: allow.has(n), disabled: ro }, (on) => { on ? allow.add(n) : allow.delete(n); drawRoles(); }).el));
      const extraAllow = E.field("ui:text-field", { label: L.allowMore, placeholder: "host.example.com, connector-a:resource", disabled: ro });
      const roles = (info.roles || []).map((x) => ({ ...x }));
      const roleList = E.h("div", { class: "cards" });
      // A role narrows within allow: its choices are what allow names, by kind.
      const llmNames = () => [...allow].filter((n) => kinds[n] === "llm");
      const connNames = () => [...allow].filter((n) => kinds[n] !== "llm");
      const folders = () => [...new Set(["work", "out", "share", ...roles.flatMap((x) => x.write || [])])];
      const pickers = [];
      const drawRoles = () => {
        pickers.length = 0;
        roleList.replaceChildren(...roles.map((x, i) => {
          const p = {
            llms: scopePicker(E, L.llms, llmNames(), x.llms, ro),
            connections: scopePicker(E, L.conns, connNames(), x.connections, ro),
            write: scopePicker(E, L.write, folders(), x.write, ro, [L.writeAny, L.pick, L.writeNone]),
          };
          pickers[i] = p;
          const writeSum = x.write == null ? L.roleWriteAny : x.write.length ? x.write.join(", ") : L.roleWriteNone;
          const llmSum = x.llms == null ? L.narrowNot : x.llms.length ? x.llms.join(", ") : L.noneAtAll;
          const shellSum = x.shell === false ? L.roleShellOff : L.roleShellOn;
          const summary = `${x.name || L.roleName} · ${llmSum} · ${writeSum} · ${shellSum}`;
          return E.h("div", { class: "expander" }, E.kb("ui:disclosure", { summary, open: !x.name },
            E.field("ui:text-field", { label: L.roleName, value: x.name || "", disabled: ro, required: true }, (v) => { x.name = v; }).el,
            row(E, L.llms, p.llms.el, null, true), row(E, L.conns, p.connections.el, null, true), row(E, L.write, p.write.el, null, true),
            row(E, L.shell, E.field("ui:switch", { label: L.shell, hide_label: true, value: x.shell !== false, disabled: ro }, (v) => { x.shell = !!v; }).el),
            E.field("ui:text-field", { label: L.instr, value: x.instructions || "", disabled: ro }, (v) => { x.instructions = v; }).el,
            E.h("div", { class: "row end" }, E.btn(L.remove, "ghost", () => { roles.splice(i, 1); drawRoles(); }, { disabled: ro }))));
        }));
      };
      drawRoles();
      const raw = E.field("ui:textarea", { label: L.raw, hide_label: true, value: l.text, rows: 14, disabled: ro });
      raw.input?.setAttribute("spellcheck", "false"); raw.input?.classList.add("mono");
      // Ask cpt what it would widen before saving; widening is said in words, and asked again.
      const save = async (body) => {
        try {
          const c = await E.api("POST", `/api/labels/${encodeURIComponent(l.compartment)}/check`, body);
          if (c.ok !== true) return E.toast(`${L.notSaved}: ${c.error}`, "bad");
          if (c.widens) {
            const yes = await E.modalStack(L.widens, [E.callout("danger", c.widens, L.widensHint)], () => true, { label: L.widenSave, variant: "danger" });
            if (!yes) return;
          }
          const r2 = await E.api("PUT", `/api/labels/${encodeURIComponent(l.compartment)}`, { was: l.sha256, ...body });
          if (!r2.saved) return E.toast(`${L.notSaved}: ${(r2.problems || []).join(" / ")}`, "bad");
          E.toast(c.widens ? L.labelSaved : `${L.labelSaved} — ${L.narrows}`);
          await E.reload(); again();
        } catch (e) { E.toast(e.message, "bad"); }
      };
      const collect = () => roles.map((x, i) => ({ ...x, llms: pickers[i]?.llms.get(), connections: pickers[i]?.connections.get(), write: pickers[i]?.write.get() })).filter((x) => (x.name || "").trim());
      wrap.replaceChildren(
        ...[ro ? viewOnly(E) : null, l.error ? E.callout("danger", l.error) : null].filter(Boolean),
        pick.el,
        creator,
        group(E, L.allow, L.allowHint, allowBox, extraAllow.el),
        group(E, L.roles, L.rolesHint, roleList, E.h("div", { class: "row" },
          E.btn(`＋ ${L.addRole}`, "secondary", () => { roles.push({ name: "", shell: false }); drawRoles(); }, { disabled: ro }),
          ...[...offers.values()].map((f) => E.btn(L.rolesFor(said(E, f.title)), "secondary", () => {
            const add = f.roles.filter((x) => !roles.some((y) => y.name === x.name));
            if (!add.length) return E.toast(L.rolesThere);
            roles.push(...add.map((x) => ({ name: x.name, llms: null, connections: [], write: x.write, shell: x.shell === true })));
            drawRoles();
          }, { disabled: ro, small: true })),
          offers.size ? E.kb("ui:text", { text: L.rolesForHint, variant: "caption" }) : null)),
        E.h("div", { class: "row end" }, E.btn(L.save, "primary", () => save({ allow: [...allow, ...list(extraAllow.get())], roles: collect() }), { disabled: ro })),
        E.kb("ui:disclosure", { summary: L.raw }, raw.el, E.h("div", { class: "row end" }, E.btn(L.save, "primary", () => save({ text: raw.input.value }), { disabled: ro }))));
    };
    draw();
  }).catch((e) => wrap.replaceChildren(E.callout("danger", e.message)));
  return wrap;
}

// ---------------------------------------------------------------- voice and the projects' forms
function devices(E, arg, again, go) {
  const wrap = E.h("div", {}, loading(E));
  Promise.all([
    E.api("GET", "/api/forms"),
    E.api("GET", "/api/llms").catch(() => ({})),
    E.api("GET", "/api/labels").catch(() => ({})),
    E.api("GET", "/api/forms/available").catch((e) => ({ error: e.message, items: [] })),
    E.api("GET", "/api/operator").catch(() => ({})),
  ]).then(([r, llms, labels, available, op]) => {
    const ro = !r.person;
    const choices = {
      ...labelChoices(labels),
      agents: (llms.agents?.items || []).map((a) => a.name),
      llms: (llms.connections || []).filter((c) => c.kind === "llm").map((c) => c.name),
      connections: (llms.connections || []).map((c) => c.name),
      compartments: E.S.desc.compartments || [],
      efforts: [...new Set((llms.agents?.items || []).flatMap((a) => a.efforts || []))],
      models: [...new Set((llms.agents?.items || []).flatMap((a) => (a.models || []).map((m) => m.model)))],
    };
    const noAI = withoutAI(labels);
    const updates = new Map((available.items || []).filter((f) => f.state === "update-available").map((f) => [f.settings_file, f]));
    const install = (f) => E.saveSetting("POST", "/api/forms/install", { project: f.project, sha256: f.sha256 }, again);
    const ctx = { updates, install, choices, noAI, pending: [...pendingFiles(op.status)], accepted: r.accepted !== false, person: !ro, again, go };
    const voiceNote = E.callout(E.S.desc.voice ? "success" : "info", E.S.desc.voice ? L.voiceOn : L.voiceOff);
    if (!E.S.desc.voice) voiceNote.append(E.h("div", { class: "row" }, E.btn(L.extSetup, "primary", () => go("ext"), { small: true })));
    const voice = group(E, L.voice, null, voiceNote);
    const wantedFile = typeof arg === "object" ? arg?.file : null;
    const forms = (r.items || []).map((f) => formCard(E, f, ctx, f.form?.file === wantedFile));
    const stateWord = { "not-installed": L.formNotInstalled, current: L.formCurrent, "update-available": L.formUpdate, "asset-missing": L.formAssetMissing, "registration-conflict": L.formConflict };
    // A form already in is above, with its update; here is only what can still be put in.
    const shown = new Set((r.items || []).map((f) => f.form.file));
    const allCandidates = (available.items || []).filter((f) => f.state !== "current" && !(f.state === "update-available" && shown.has(f.settings_file)));
    const wantedCandidates = wantedFile ? allCandidates.filter((f) => f.settings_file === wantedFile) : [];
    const candidates = (wantedCandidates.length ? wantedCandidates : allCandidates).map((f) => {
      if (f.error) return E.h("div", { class: "expander" }, E.callout("warning", String(f.path || L.availableForms), String(f.error)));
      const title = said(E, f.title) || f.project;
      const blocked = f.state === "current" || f.state === "registration-conflict";
      return E.h("div", { class: "expander" },
        E.h("div", { class: "row" }, E.h("strong", { text: title }), E.kb("ui:badge", { label: stateWord[f.state] || f.state, tone: f.state === "current" ? "success" : "neutral" }),
          E.h("span", { style: { "margin-left": "auto" } }, canQuick(f) && ctx.accepted ? E.btn(L.quick, "primary", () => quickSetup(E, f, again), { small: true, disabled: ro || blocked }) : null,
            E.btn(L.installForm, "secondary", () => install(f), { small: true, disabled: ro || blocked }))),
        f.state === "not-installed" ? stepsBar(E, setupSteps({ installed: false, file: f.settings_file, pending: ctx.pending })) : null,
        E.kb("ui:text", { text: `${f.settings_file} — ${f.path}`, variant: "caption" }),
        f.description ? E.kb("ui:text", { text: said(E, f.description), variant: "caption" }) : null);
    });
    wrap.replaceChildren(...[
      voice,
      ...(r.problems || []).map((p) => E.callout("danger", p)),
      available.error ? E.callout("warning", String(available.error)) : null,
      group(E, L.forms, L.formsHint, forms.length ? E.h("div", { class: "forms-list" }, forms) : E.kb("ui:text", { text: L.noForms, variant: "muted" })),
      candidates.length ? group(E, L.availableForms, L.availableFormsHint, E.h("div", { class: "forms-list" }, candidates)) : null,
    ].filter(Boolean));
  }).catch((e) => wrap.replaceChildren(E.callout("danger", e.message)));
  return wrap;
}

const said = (E, v) => (v && typeof v === "object" ? v[E.S.desc?.config.locale === "en" ? "en" : "ja"] || v.ja || v.en || "" : v || "");

// What a form's fields may choose from the labels, each with its compartment.
function labelChoices(labels) {
  const items = labels.items || [];
  const named = (names) => items.flatMap((l) => (names(l) || []).filter(Boolean).map((x) => ({ value: x, label: `${x} — ${l.compartment}`, compartment: l.compartment })));
  return {
    "compartment-folders": items.filter((l) => l.compartment !== "common" && l.folder).map((l) => ({ value: l.folder, label: `${l.compartment}: ${l.folder}`, compartment: l.compartment })),
    roles: named((l) => (l.label?.roles || []).map((x) => x.name)),
    channels: named((l) => l.label?.channel),
    intakes: named((l) => l.label?.intake),
  };
}
// The compartments whose label allows no AI (nothing is said when cpt did not answer).
function withoutAI(labels) {
  const kinds = Object.fromEntries((labels.names || []).map((n) => [n.name, n.kind]));
  return labels.names ? (labels.items || []).filter((l) => l.label && !(l.label.allow || []).some((n) => kinds[n] === "llm")).map((l) => l.compartment) : [];
}

// A form that needs nothing decided but the compartments it is used in.
const canQuick = (a) => !a.error && a.state !== "registration-conflict" && a.form && quickValues(a.form, a.settings, [], {}) !== null;

// An extension set up in one go: choose the compartments, see what is written, and accept.
async function quickSetup(E, a, after) {
  const title = said(E, a.title) || a.project;
  const fail = (e) => E.toast(`${L.notSaved}: ${e}`, "bad");
  try {
    const [labels, exts] = await Promise.all([E.api("GET", "/api/labels"), E.api("GET", "/api/extensions")]);
    const choices = labelChoices(labels), noAI = withoutAI(labels);
    const all = (labels.items || []).filter((l) => l.compartment !== "common" && !l.error).map((l) => l.compartment);
    const usable = all.filter((c) => !noAI.includes(c) && quickValues(a.form, a.settings, [c], choices));
    if (!usable.length) return E.toast(L.quickNone, "bad");
    const ask = { project: a.project, sha256: a.sha256 };
    const plan = await E.api("POST", "/api/forms/setup", { ...ask, compartments: usable, check: true });
    if (!plan.roles) return fail((plan.problems || []).join(" / "));
    const scopes = a.settings?.values?.cpt?.scopes || [];
    const before = [scopes.filter((c) => usable.includes(c)), usable.filter((c) => c === E.S.compartment), usable.slice(0, 1)].find((x) => x.length);
    const chosen = new Set(before);
    const there = new Set((exts.panels || []).filter((p) => p.state !== "missing").map((p) => p.name));
    const panels = (exts.presets || []).filter((p) => p.kind === "panel" && programOf(p) === `cpt-${a.project}` && !there.has(p.name))
      .map((p) => ({ name: p.name, title: panelTitle(p), program: p.program, args: p.args || [], timeout: p.timeout || 120 }));
    // The program that draws its panels is not on this machine: settings alone show nothing.
    const absent = (exts.not_found || []).includes(`cpt-${a.project}`) && !(exts.panels || []).some((p) => p.state !== "missing" && programOf(p) === `cpt-${a.project}`);
    const roleLine = (r) => `${r.name} — ${[said(E, r.title), L.roleWrites(r.write), r.shell ? L.roleShellOn : L.roleShellOff].filter(Boolean).join(" · ")}`;
    const will = E.h("ul", { "aria-live": "polite" });
    const draw = () => will.replaceChildren(...[
      ...plan.roles.filter((r) => chosen.has(r.compartment)).map((r) => E.h("li", {}, L.quickRole(r.compartment), r.widens ? E.h("div", { class: "muted", text: `${L.widens}: ${r.widens}` }) : null,
        E.h("ul", {}, a.form.roles.map((x) => E.h("li", { text: roleLine(x) }))))),
      a.state === "current" ? null : E.h("li", { text: L.quickForm }),
      E.h("li", { text: L.quickSettings(a.settings_file) }),
      panels.length ? E.h("li", { text: L.quickPanels(panels.map((p) => p.title).join(", ")) },
        E.h("ul", {}, panels.map((p) => E.h("li", { class: "mono", text: [p.program, ...p.args].join(" ") })))) : null,
      absent ? E.h("li", { text: L.quickAbsent(`cpt-${a.project}`) }) : null].filter(Boolean));
    draw();
    const checks = E.h("div", { class: "checks" }, all.map((c) => E.field("ui:checkbox", { label: noAI.includes(c) ? `${c}（${L.quickNoAI}）` : c, value: chosen.has(c), disabled: !usable.includes(c) },
      (on) => { on ? chosen.add(c) : chosen.delete(c); draw(); }).el));
    const yes = await E.modalStack(`${L.quick}: ${title}`, [E.kb("ui:text", { text: L.quickHint, variant: "caption" }), E.h("strong", { text: L.quickIn }), checks, E.h("strong", { text: L.quickWill }), will],
      () => (chosen.size ? true : (E.toast(L.quickPick, "bad"), undefined)), { label: L.quickRun, variant: "primary" });
    if (!yes) return;
    const compartments = [...chosen];
    const r = await E.api("POST", "/api/forms/setup", { ...ask, compartments, values: quickValues(a.form, a.settings, compartments, choices), if_sha256: a.settings?.sha256 || "", panels, widen: true });
    const saved = await E.settled(r, absent ? L.quickAbsent(`cpt-${a.project}`) : L.quickDone(title));
    await E.reload();
    if (saved) E.refreshAll();
    after();
  } catch (e) { fail(e.message); after(); }
}

const STEP_WORDS = { install: "setupInstall", allow: "setupAllow", fill: "setupFill", accept: "setupAccept" };
// The way from a form to settings in effect, the same for every project's form.
function stepsBar(E, steps) {
  return E.h("ol", { class: "setup-steps" }, steps.map((s, i) => E.h("li", { "data-done": String(s.done), "aria-current": s.now ? "step" : undefined },
    E.h("span", { class: "setup-step-mark", "aria-hidden": "true", text: s.done ? "✓" : String(i + 1) }), L[STEP_WORDS[s.id]])));
}

// What was typed and not saved, by form: opening another page of the settings (to make a
// role) and coming back does not lose it. It goes with the window.
const drafts = new Map();
// The forms being worked on stay open through saving and accepting.
const opened = new Set();

// A form drawn from its schema: values in, values out. cpt (and the project) decide what holds.
function formCard(E, f, ctx, open = false) {
  const { choices, again, go } = ctx;
  const { schema } = f.form;
  const ro = !ctx.person || !ctx.accepted;
  const title = said(E, f.form.title);
  const roles = formRoles(f.form);
  const kept = drafts.get(f.name);
  if (open) opened.add(f.name);
  // The draft keeps the sha256 it was read with: a file changed meanwhile is refused on save.
  const draft = kept || { values: JSON.parse(JSON.stringify(f.values || {})), sha256: f.sha256 || "", scopes: new Set() };
  const values = draft.values;
  const rolesOf = (c) => (choices.roles || []).filter((x) => x.compartment === c).map((x) => x.value);
  const chip = E.h("span", {});
  const steps = E.h("div", {});
  const note = E.h("div", { "aria-live": "polite" });
  const body = E.h("div", { class: "settings-pane-body" });
  const drawState = () => {
    const changed = drafts.has(f.name);
    const set = isSet(f);
    if (f.error) {
      chip.replaceChildren(E.kb("ui:badge", { label: L.unread, tone: "neutral" }));
      steps.replaceChildren(...(ctx.person ? [] : [E.kb("ui:text", { text: L.unreadHint, variant: "caption" })]));
      dropDraft.hidden = !changed;
      return;
    }
    const now = setupSteps({ installed: true, set, draft: changed, file: f.form.file, pending: ctx.pending, outdated: !!newer });
    chip.replaceChildren(changed || set ? stateChip(E, changed ? "draft" : ctx.pending.includes(f.form.file) ? "waiting" : "effective") : E.kb("ui:badge", { label: L.notSet, tone: "neutral" }));
    steps.replaceChildren(now.some((x) => x.now) ? stepsBar(E, now) : E.kb("ui:text", { text: `✓ ${L.setupDone}`, variant: "caption" }));
    dropDraft.hidden = !changed;
  };
  const touch = () => { drafts.set(f.name, draft); opened.add(f.name); note.replaceChildren(); drawState(); };
  const back = { section: "devices", arg: { file: f.form.file }, title };
  const newer = ctx.updates.get(f.form.file);
  let update = null;
  if (newer) {
    update = E.callout("info", L.formOld, L.formOldHint);
    update.append(E.h("div", { class: "row" }, E.btn(L.updateForm, "primary", () => { opened.add(f.name); ctx.install(newer); }, { small: true, disabled: ro })));
  }
  const dropDraft = E.btn(L.discard, "ghost", () => { drafts.delete(f.name); again(); });
  dropDraft.title = L.draftKept;

  // What an entry needs of its compartment before it can work: an AI it may use, and roles.
  const needs = (entrySchema, entry, c) => {
    if (!roles.length) return [];
    const out = [];
    if (ctx.noAI.includes(c)) {
      const w = E.callout("warning", L.needAI(c), L.needAIHint);
      w.append(E.h("div", { class: "row" }, E.btn(L.openCompartments, "secondary", () => go("compartments", c, back), { small: true })));
      out.push(w);
    }
    const lacking = roles.filter((x) => !rolesOf(c).includes(x.name));
    if (lacking.length) {
      const lines = () => E.h("ul", {}, lacking.map((x) => E.h("li", {}, E.h("strong", { text: x.name }),
        ` — ${[said(E, x.title), L.roleWrites(x.write), x.shell ? L.roleShellOn : L.roleShellOff].filter(Boolean).join(" · ")}`)));
      const make = async () => {
        const path = `/api/forms/${encodeURIComponent(f.name)}/roles`;
        try {
          let r = await E.api("POST", path, { compartment: c });
          if (!r.saved && r.widens) {
            const yes = await E.modalStack(`${L.makeRoles}: ${c}`, [E.callout("warning", `${L.widens}: ${r.widens}`, L.makeRolesHint), lines()], () => true, { label: L.makeRoles, variant: "primary" });
            if (!yes) return;
            r = await E.api("POST", path, { compartment: c, widen: true });
          }
          if (!r.saved && !r.already) return E.toast(`${L.notSaved}: ${[...(r.problems || []), ...(r.conflicts || []).map((x) => (typeof x === "string" ? x : JSON.stringify(x)))].join(" / ")}`, "bad");
          fillEntry(entrySchema, entry, c, choices, roles, [...rolesOf(c), ...lacking.map((x) => x.name)]);
          touch();
          E.toast(L.labelSaved);
          await E.reload();
          again();
        } catch (e) { E.toast(e.message, "bad"); }
      };
      const w = E.callout("warning", L.needRoles(c), L.makeRolesHint);
      w.append(lines(), E.h("div", { class: "row" }, E.btn(L.makeRoles, "primary", make, { small: true, disabled: ro })));
      out.push(w);
    }
    return out;
  };

  const addEntry = async (table, s, byCompartment) => {
    const source = s["x-entry-choices-from"] ? choices[s["x-entry-choices-from"]] || [] : null;
    const free = (source || []).map(choiceOf).filter((o) => o.value && table[o.value] == null);
    if (source && !free.length) return E.toast(L.noEntryChoices, "bad");
    const pick = source
      ? E.field("ui:select", { label: L.entryName, value: (free.find((o) => o.value === E.S.compartment) || free[0]).value, options: free })
      : E.field("ui:text-field", { label: L.entryName, required: true });
    const n = await E.modalStack(L.addEntry, pick.el, () => pick.get().trim(), { label: L.addEntry, variant: "primary" });
    if (!n) return;
    if (!/^[A-Za-z0-9_-]+$/.test(n)) return E.toast(L.badEntryName, "bad");
    putEntries(table, s, [n], byCompartment);
  };
  const putEntries = (table, s, names, byCompartment) => {
    for (const n of names) {
      table[n] = {};
      if (byCompartment) fillEntry(s.additionalProperties, table[n], n, choices, roles, rolesOf(n));
    }
    followScopes(schema, values, draft.scopes);
    touch(); drawBody();
  };
  // Scopes without a single entry: said where the entries go, with a way to add them.
  const noEntries = (k, s, table) => {
    const none = entryless(schema, values, f.others);
    if (none?.table !== k) return null;
    const c = E.callout("warning", L.noEntries(said(E, s.title) || k), L.noEntriesHint(none.compartments.join(", ")));
    const known = none.compartments.filter((n) => (choices.compartments || []).includes(n));
    if (known.length) c.append(E.h("div", { class: "row" }, E.btn(L.addThese, "primary", () => putEntries(table, s, known, true), { small: true, disabled: ro })));
    return c;
  };
  const fields = (sub, obj, path, compartment = null) => {
    const out = [];
    const ordered = Object.entries(sub.properties || {}).sort((a, b) => (a[1]["x-order"] ?? 500) - (b[1]["x-order"] ?? 500));
    for (const [k, s] of ordered) {
      const label = `${said(E, s.title) || k}${(sub.required || []).includes(k) ? `（${L.required}）` : ""}`;
      const help = said(E, s.description) || undefined;
      if (s.type === "object" && s.additionalProperties) {
        obj[k] = obj[k] || {};
        const byCompartment = path === "" && compartmentTables(schema).includes(k);
        const entries = Object.keys(obj[k]).filter((n) => obj[k][n] !== null).map((n) => {
          const entry = (obj[k][n] = obj[k][n] || {});
          return E.h("div", { class: "expander" }, E.kb("ui:disclosure", { summary: `${said(E, s.title) || k}: ${n}`, open: true },
            ...(byCompartment ? needs(s.additionalProperties, entry, n) : []),
            ...fields(s.additionalProperties, entry, `${path}${k}.${n}.`, byCompartment ? n : compartment),
            E.h("div", { class: "row end" }, E.btn(L.remove, "ghost", () => { obj[k][n] = null; followScopes(schema, values, draft.scopes); touch(); drawBody(); }, { disabled: ro }))));
        });
        out.push(group(E, label, help, E.h("div", { class: "forms-list" }, byCompartment ? noEntries(k, s, obj[k]) : null, entries,
          E.h("div", { class: "row" }, E.btn(`＋ ${L.addEntry}`, "secondary", () => addEntry(obj[k], s, byCompartment), { disabled: ro })))));
      } else if (s.type === "object") {
        obj[k] = obj[k] || {};
        const inner = fields(s, obj[k], `${path}${k}.`, compartment);
        out.push(s["x-collapsed"] === true
          ? E.kb("ui:disclosure", { summary: label }, help ? E.kb("ui:text", { text: help, variant: "caption" }) : null, ...inner)
          : group(E, label, help, ...inner));
      } else {
        const from = s["x-choices-from"];
        const options = s.enum || (from ? scopedChoices(choices[from], compartment, k, from, roles) : null);
        const locked = `${path}${k}` === "cpt.scopes" ? usedCompartments(schema, values) : [];
        const control = from === "roles" && roles.length && !options.length && isUnset(obj[k])
          ? E.kb("ui:text", { text: L.rolesFirst, variant: "muted" })
          : input(E, s, obj[k], ro, (x) => { obj[k] = x; touch(); }, options, locked);
        out.push(row(E, label, control, [help, locked.length ? L.scopeUsed : null].filter(Boolean).join(" ") || undefined, s.type === "array" || s["x-path"] === true));
      }
    }
    return out;
  };
  const drawBody = () => body.replaceChildren(...fields(schema, values, ""));
  const save = async () => {
    const empty = missing(schema, values, (s, k) => said(E, s.title) || k);
    const refuse = (head, lines) => { note.replaceChildren(E.callout("danger", head, lines.join("\n"))); note.scrollIntoView({ block: "nearest" }); };
    if (empty.length) return refuse(L.fillFirst, empty.map((x) => x.join(" › ")));
    const none = entryless(schema, values, f.others);
    if (none) { drawBody(); return refuse(L.noEntries(said(E, schema.properties[none.table].title) || none.table), [L.noEntriesHint(none.compartments.join(", "))]); }
    try {
      const r = await E.api("PUT", `/api/forms/${encodeURIComponent(f.name)}`, { values, if_sha256: draft.sha256 });
      if (!r.saved && !r.written) return refuse(L.notSaved, r.problems || []);
      if (await E.settled(r)) drafts.delete(f.name);
      await E.reload();
      again();
    } catch (e) { refuse(L.notSaved, [e.message]); }
  };
  const usesChoice = (x, name) => x && typeof x === "object" && (x["x-choices-from"] === name || Object.values(x).some((v) => usesChoice(v, name)));
  // A form that does not say its roles can only point at where roles are made.
  let roleHelp = null;
  if (!roles.length && usesChoice(schema, "roles") && !(choices.roles || []).length) {
    roleHelp = E.callout("warning", L.rolesMissing, L.rolesMissingHint);
    roleHelp.append(E.h("div", { class: "row" }, E.btn(L.openCompartments, "secondary", () => go("compartments", undefined, back), { small: true })));
  }
  drawState(); drawBody();
  return E.h("div", { class: "expander" }, E.kb("ui:disclosure", { summary: `${title} — ${f.form.file}`, open: opened.has(f.name) || (!f.error && Object.keys(f.values || {}).length === 0) },
    steps, update,
    f.error && ctx.person ? E.callout("warning", String(f.error)) : null,
    ctx.person && !ctx.accepted ? E.callout("info", L.setupBlocked) : null,
    f.form.description ? E.kb("ui:text", { text: said(E, f.form.description), variant: "caption" }) : null,
    roleHelp,
    body, note,
    E.h("div", { class: "row end" }, chip, dropDraft, E.btn(L.saveOn, "primary", save, { disabled: ro }))));
}
const isUnset = (v) => v == null || v === "" || (Array.isArray(v) && !v.length);

// One field. `opts` are its choices, already narrowed to where it is; `locked` ones stay on.
function input(E, s, v, ro, set, opts, locked = []) {
  if (s.type === "boolean") return E.field("ui:switch", { label: "", hide_label: true, value: v ?? s.default ?? false, disabled: ro }, (x) => set(!!x)).el;
  if (s.type === "array") {
    if (opts && opts.length) {
      const chosen = new Set(v || []);
      return E.h("div", { class: "checks" }, opts.map((raw) => { const o = choiceOf(raw); return E.field("ui:checkbox", { label: o.label, value: chosen.has(o.value), disabled: ro || locked.includes(o.value) }, (on) => { on ? chosen.add(o.value) : chosen.delete(o.value); set([...chosen]); }).el; }));
    }
    return E.field("ui:textarea", { label: "", hide_label: true, value: (v || []).join("\n"), rows: 3, disabled: ro }, (x) => set(list(x))).el;
  }
  if (opts && opts.length) {
    const vals = opts.map(choiceOf);
    const known = v == null || vals.some((o) => o.value === String(v));
    const f = E.field(vals.length <= 4 && !s["x-choices-from"] ? "ui:segmented" : "ui:select", { label: "", hide_label: true, value: v == null ? "" : String(v),
      options: [...(s.default == null ? [{ value: "", label: L.unset }] : []), ...vals, ...(known ? [] : [{ value: String(v), label: String(v) }])], disabled: ro },
      (x) => set(x === "" ? null : s.type === "integer" || s.type === "number" ? Number(x) : x));
    return f.el;
  }
  const num = s.type === "integer" || s.type === "number";
  return E.field("ui:text-field", { label: "", hide_label: true, type: num ? "number" : "text", min: s.minimum, max: s.maximum, value: v ?? "", placeholder: s.default != null ? String(s.default) : s["x-path"] ? "/absolute/path" : undefined, disabled: ro },
    (x) => set(x === "" ? null : num ? Number(x) : x)).el;
}

// ---------------------------------------------------------------- look, keys, raw files
function look(E, _a, again) {
  const c = E.S.desc.config;
  const set = (key, then) => (v) => E.setValue(key, v).then((ok) => { if (ok && then) then(); });
  const seg = (name, values, current, labels, after) => E.field(values.length <= 5 ? "ui:segmented" : "ui:select", { label: name, hide_label: true, value: current, options: E.opts(values, labels) }, set(after.key, after.then)).el;
  const themes = ["auto", "light", "dark", ...Object.keys(c.theme)];
  const accent = E.h("input", { type: "color", class: "color", value: c.look.accent, "aria-label": L.accent, onchange: (e) => E.setValue("look.accent", e.target.value) });
  const scale = E.field("ui:slider", { label: L.scale, hide_label: true, min: 0.75, max: 1.5, step: 0.05, value: c.look.font_scale }, (v) => E.setValue("look.font_scale", Number(v)));
  const secs = E.field("ui:text-field", { label: L.seconds, hide_label: true, type: "number", min: 2, max: 3600, value: c.refresh.seconds });
  secs.input?.addEventListener("change", () => E.setValue("refresh.seconds", Number(secs.get())));
  const applyPreset = async (theme, style, density) => {
    E.S.themeOverride = null;
    await E.setValue("look.theme", theme);
    await E.setValue("look.style", style);
    await E.setValue("look.density", density);
    again();
  };
  const presetRow = E.h("div", { class: "row" },
    E.btn(L.presetStd, "secondary", () => applyPreset("auto", "standard", "comfortable"), { small: true }),
    E.btn(L.presetDark, "secondary", () => applyPreset("dark", "midnight-signal", "comfortable"), { small: true }),
    E.btn(L.presetCompact, "secondary", () => applyPreset("auto", "paper-minimal", "compact"), { small: true }));
  return E.h("div", {},
    group(E, L.look, null,
      row(E, L.lookPresets, presetRow, L.lookPresetsHint),
      row(E, L.theme, seg(L.theme, themes, c.look.theme, null, { key: "look.theme", then: () => { E.S.themeOverride = null; again(); } })),
      row(E, L.style, seg(L.style, STYLES, c.look.style || "standard", null, { key: "look.style", then: again }), L.styleHint),
      row(E, L.density, seg(L.density, ["comfortable", "compact"], c.look.density, [L.comfortable, L.compact], { key: "look.density", then: again })),
      row(E, L.accent, accent, L.accentHint),
      row(E, `${L.scale} (${c.look.font_scale})`, scale.el)),
    group(E, L.behaviour, null,
      row(E, L.locale, seg(L.locale, ["ja", "en"], c.locale, ["日本語", "English"], { key: "locale", then: again })),
      row(E, L.seconds, secs.el),
      row(E, L.start, E.field("ui:select", { label: L.start, hide_label: true, value: c.start, options: Object.keys(c.layout).map((n) => ({ value: n, label: c.layout[n].title || n })) }, set("start")).el),
      row(E, L.surface, E.kb("ui:text", { text: E.S.desc.surface || L.noSurface, variant: "muted" }))));
}

function keys(E) {
  return group(E, L.keys, `[keys] — ${E.S.desc.commands.join(", ")}`, E.keysTable(E.S.desc.config.keys));
}

function file(E) {
  const ta = E.field("ui:textarea", { label: L.file, hide_label: true, rows: 22 });
  ta.input?.setAttribute("spellcheck", "false"); ta.input?.classList.add("mono");
  const msg = E.h("div", {}, E.kb("ui:text", { text: L.fileHint, variant: "muted" }));
  E.api("GET", "/api/settings").then((r) => { ta.input.value = r.text; ta.value = r.text; msg.replaceChildren(E.kb("ui:text", { text: `${r.path} — ${L.fileHint}`, variant: "muted" })); });
  return E.h("div", {}, msg, ta.el, E.h("div", { class: "row end" }, E.btn(L.save, "primary", async () => {
    try { const r = await E.api("PUT", "/api/settings", { text: ta.input.value }); if (r.saved) { E.toast(L.saved); await E.reload(); } else msg.replaceChildren(E.callout("danger", L.notSaved, r.problems.join("\n"))); } catch (e) { msg.replaceChildren(E.callout("danger", e.message)); }
  })));
}

// ---------------------------------------------------------------- extension registration
const presetTitle = (p) => ({ desk: L.presetDesk, "desk-chat": L.presetDeskChat }[p.id] || p.name || p.id);
const panelTitle = (p) => presetTitle(p).replace(/（.*）|\(.*\)/, "");
// The form writes a governed operator file through the server. It never runs the program
// it registers: cpt pins the bytes, and the person's own save puts them in effect (src/own.rs).
function ext(E, arg, again, go) {
  const wrap = E.h("div", {}, loading(E));
  const setField = (f, v) => {
    f.value = v;
    if (f.input) {
      if (f.input.type === "checkbox") f.input.checked = !!v;
      else f.input.value = v ?? "";
    }
  };
  const argLines = (v) => String(v || "").split("\n").map((x) => x.replace(/\r$/, "")).filter((x) => x.trim());
  const stateChipOf = (state) => {
    const label = { active: L.extActive, waiting: L.waiting, written: L.extWritten, missing: L.extMissing }[state] || state;
    const tone = { active: "success", waiting: "warning", written: "info", missing: "neutral" }[state] || "neutral";
    return E.kb("ui:badge", { label, tone });
  };
  E.api("GET", "/api/extensions").then((r) => {
    const ro = !r.person;
    const panels = r.panels || [];
    const presets = r.presets || [];
    const panelPresets = presets.filter((p) => p.kind === "panel");
    const voicePreset = presets.find((p) => p.kind === "voice");

    // Panel registration form. Arguments are one per line because command is an argv array,
    // not a shell command line.
    const name = E.field("ui:text-field", { label: L.panelName, required: true, disabled: ro, placeholder: "desk-chat" });
    const title = E.field("ui:text-field", { label: L.panelTitle, disabled: ro });
    const program = E.field("ui:text-field", { label: L.programPath, required: true, disabled: ro, placeholder: "/abs/path/program" });
    const args = E.field("ui:textarea", { label: L.argsLines, rows: 5, disabled: ro });
    args.input?.setAttribute("spellcheck", "false"); args.input?.classList.add("mono");
    const timeout = E.field("ui:text-field", { label: L.timeoutSec, value: "120", disabled: ro, placeholder: "120" });
    const replace = E.field("ui:checkbox", { label: L.replaceExisting, value: false, disabled: ro });
    const msg = E.h("div", {});
    const fillPanel = (p, replacing) => {
      setField(name, p.name || "");
      setField(title, p.title || "");
      setField(program, p.program || "");
      setField(args, (p.args || []).join("\n"));
      setField(timeout, String(p.timeout || 120));
      setField(replace, !!replacing);
      msg.replaceChildren();
    };
    const presetButtons = panelPresets.map((p) => E.btn(presetTitle(p), "secondary", () => fillPanel({ ...p, title: panelTitle(p) }, panels.some((x) => x.name === p.name && x.state !== "missing")), { small: true, disabled: ro }));
    const deskPreset = panelPresets.find((p) => p.id === "desk");
    const deskChatPreset = panelPresets.find((p) => p.id === "desk-chat");
    if (deskPreset && deskChatPreset) {
      presetButtons.unshift(E.btn(L.presetDeskPair, "primary", async () => {
        const pair = [deskPreset, deskChatPreset];
        const replacing = pair.some((p) => panels.some((x) => x.name === p.name && x.state !== "missing"));
        const detail = pair.map((p) => `${p.name}: ${[p.program, ...(p.args || [])].join(" ")}`).join("\n");
        const yes = await E.modalStack(
          L.presetDeskPair,
          [E.callout(replacing ? "warning" : "info", L.presetDeskPairHint, L.extSetupHint), E.kb("ui:code", { code: detail })],
          () => true,
          { label: L.writeRegistration, variant: "primary" }
        );
        if (!yes) return;
        const panelsBody = pair.map((p) => ({ name: p.name, title: panelTitle(p), program: p.program, args: p.args || [], timeout: p.timeout || 120 }));
        await E.saveSetting("POST", "/api/extensions/panels", { panels: panelsBody, replace: replacing }, () => again());
      }, { small: true, disabled: ro }));
    }
    const panelCards = panels.length ? panels.map((p) => {
      const used = (p.used_in || []).join(", ");
      const command = p.kind === "static" ? `${L.extStatic}: ${p.file || ""}` : (p.command || []).join("\n");
      return E.h("div", { class: "expander" },
        E.h("div", { class: "row" }, E.h("strong", { text: p.title || p.name }), stateChipOf(p.state),
          p.program_state === "changed" ? E.badgeEl(L.pinChanged, "warning") : p.program_state === "missing" ? E.badgeEl(L.pinMissing, "danger") : null,
          E.h("span", { class: "muted", text: p.name }),
          E.h("span", { style: { "margin-left": "auto" } }, E.btn(p.state === "missing" ? L.registerThis : L.editRegistration, "ghost", () => {
            const preset = panelPresets.find((x) => x.name === p.name);
            fillPanel(p.program ? p : { ...p, ...(preset || {}) }, p.state !== "missing");
          }, { small: true, disabled: ro }))),
        E.kb("ui:text", { text: `${L.extUsedIn}: ${used || L.extNoUse}`, variant: "caption" }),
        command ? E.h("pre", { class: "mono", text: command }) : null,
        p.sha256 ? E.kb("ui:text", { text: `${L.extSha}: ${String(p.sha256).slice(0, 12)}…`, variant: "caption" }) : null);
    }) : [E.kb("ui:text", { text: L.noExtPanels, variant: "muted" })];

    const savePanel = E.btn(L.writeRegistration, "primary", async () => {
      const body = { name: name.get(), title: title.get(), program: program.get(), args: argLines(args.input?.value ?? args.get()), timeout: Number(timeout.get() || 120), replace: !!replace.get() };
      msg.replaceChildren();
      const ok = await E.saveSetting("POST", "/api/extensions/panel", body, () => again());
      if (!ok) msg.replaceChildren(E.callout("danger", L.notSaved));
    }, { disabled: ro });

    // Voice uses the same registration file and the same save, but has no name:
    // ext/console.toml has one [voice] table.
    const vProgram = E.field("ui:text-field", { label: L.programPath, required: true, disabled: ro });
    const vArgs = E.field("ui:textarea", { label: L.argsLines, rows: 4, disabled: ro });
    vArgs.input?.setAttribute("spellcheck", "false"); vArgs.input?.classList.add("mono");
    const vTimeout = E.field("ui:text-field", { label: L.timeoutSec, value: "60", disabled: ro });
    const vReplace = E.field("ui:checkbox", { label: L.replaceExisting, value: false, disabled: ro });
    const fillVoice = (v, replacing) => {
      setField(vProgram, v.program || "");
      setField(vArgs, (v.args || []).join("\n"));
      setField(vTimeout, String(v.timeout || 60));
      setField(vReplace, !!replacing);
    };
    if (r.voice?.program) fillVoice(r.voice, r.voice.state !== "missing");
    else if (voicePreset) fillVoice(voicePreset, false);
    const saveVoice = E.btn(L.writeRegistration, "primary", async () => {
      const body = { program: vProgram.get(), args: argLines(vArgs.input?.value ?? vArgs.get()), timeout: Number(vTimeout.get() || 60), replace: !!vReplace.get() };
      const ok = await E.saveSetting("POST", "/api/extensions/voice", body, () => again());
      if (!ok) E.toast(L.notSaved, "bad");
    }, { disabled: ro });

    // What was asked from a panel's guidance, else the first missing panel a layout uses.
    const wanted = typeof arg === "object" ? arg?.panel : null;
    const first = panels.find((p) => p.name === wanted) || panels.find((p) => p.state === "missing" && (p.used_in || []).length) || panels.find((p) => p.state === "waiting") || panels[0];
    if (first) {
      const preset = panelPresets.find((x) => x.name === first.name);
      fillPanel(first.program ? first : { ...first, ...(preset || {}) }, first.state !== "missing");
    } else if (panelPresets[0]) {
      fillPanel({ ...panelPresets[0], title: presetTitle(panelPresets[0]) }, false);
    }

    const rawButton = E.btn(L.openRawRegistration, "ghost", () => {
      E.$("modal").close();
      E.doAction({ kind: "go", label: L.openRawRegistration, layout: "settings:operator", filter: { file: r.file || "ext/console.toml" } });
    }, { small: true });
    wrap.replaceChildren(
      ...[
        ro ? viewOnly(E) : null,
        r.read_error ? E.callout("danger", L.extReadError, String(r.read_error)) : null,
        r.parse_error ? E.callout("danger", L.extParseError, String(r.parse_error)) : null,
        ...(r.load_problems || []).map((p) => E.callout("warning", String(p))),
        (r.not_found || []).includes("cpt-desk") ? E.h("div", {}, E.callout("info", L.noDesk, L.noDeskHint(r.beside || "")), E.kb("ui:code", { code: "cargo build --release -p cpt-desk" })) : null,
      ].filter(Boolean),
      group(E, L.extSetup, L.extSetupHint,
        E.h("div", { class: "cards" }, panelCards),
        group(E, L.registerThis, null,
          panelPresets.length ? row(E, L.panelPresets, E.h("div", { class: "row" }, presetButtons), null, true) : null,
          E.h("div", { class: "row fields" }, name.el, title.el),
          program.el,
          args.el,
          E.kb("ui:text", { text: L.argsHint, variant: "caption" }),
          E.h("div", { class: "row fields" }, timeout.el, replace.el),
          msg,
          E.h("div", { class: "row end" }, rawButton, savePanel))),
      group(E, L.formsNext, L.formsHint, E.h("div", { class: "row" }, E.btn(L.forms, "secondary", () => go("devices", undefined, { section: "ext", arg, title: L.ext }), { small: true }))),
      group(E, L.voiceRegister, L.voiceRegisterHint,
        r.voice?.state ? E.h("div", { class: "row" }, stateChipOf(r.voice.state),
          r.voice.program_state === "changed" ? E.badgeEl(L.pinChanged, "warning") : r.voice.program_state === "missing" ? E.badgeEl(L.pinMissing, "danger") : null,
          E.kb("ui:text", { text: (r.voice.command || []).join(" "), variant: "caption" })) : null,
        voicePreset ? E.h("div", { class: "row" }, E.btn(L.presetVoice, "secondary", () => fillVoice(voicePreset, r.voice?.state && r.voice.state !== "missing"), { small: true, disabled: ro })) : null,
        vProgram.el, vArgs.el, E.kb("ui:text", { text: L.argsHint, variant: "caption" }),
        E.h("div", { class: "row fields" }, vTimeout.el, vReplace.el),
        E.h("div", { class: "row end" }, saveVoice)),
      group(E, L.extViews, null, E.S.desc.views.length ? E.kb("ui:list", { items: E.S.desc.views.map((v) => ({ title: v })) }) : E.emptyEl()),
      group(E, L.surface, "<config>/ext/console.toml — cpt ext status / cpt ext accept", E.kb("ui:text", { text: E.S.desc.surface || L.noSurface })));
  }).catch((e) => wrap.replaceChildren(E.callout("danger", e.message)));
  return wrap;
}
