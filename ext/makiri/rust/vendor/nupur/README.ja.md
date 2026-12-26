# Nupur（ヌプㇽ）

NupurはRubyの拡張ライブラリをRustで記述するためのバインディングレイヤーです。
Nupurを使った拡張ライブラリでは、RustからRubyのC APIを安全に利用できるようになります。
これにはRubyの値とそのクラスチェック済みハンドル、例外、メソッド・トランポリン、TypedData、GVL、および例外を発生させ得るすべてのC呼び出しに対するラッパーが含まれます。

Ruby と連携するすべての `unsafe` コードは、Nupur またはその配下のクレートに実装されています。拡張ライブラリの `Init_` も `nupur::init!` で作るため、拡張ライブラリは `forbid(unsafe_code)` にできます。

### レイヤー構成（上から順に）：

```
extension   拡張ライブラリ: 拡張に含まれる Ruby メソッド
nupur       nupur_sys 上に構築された安全な API
nupur_sys   (sys/) Ruby の C API。各呼び出しには証明（proof）を必須とする。rb-sys 上のクレート
rb-sys      生成されたバインディングとしての Ruby の C API
```

Nupurは拡張ライブラリ自体に依存しません。Nupurが拡張ライブラリから必要とするもの（内部不変条件の破綻時の例外クラスや、OOMインジェクションフック等）は、拡張ライブラリが`Init_`で登録します。拡張ライブラリは`nupur`にのみ依存し、`nupur_sys`やrb-sysには依存しません。

## Nupurが保証するもの

Nupur のルールの大半は型とクレートの依存関係に組み込まれているため、違反するコードはコンパイルエラーになります。詳細はすべて `src/lib.rs` に記載されています。

- **例外（raise）が Rust のクリーンアップ処理を飛ばさないこと** Ruby の raise は `longjmp` であり、通過する Rust フレームのデストラクタを実行しません。raise し得る C 関数の呼び出しはすべて `nupur_sys::raising` のラッパー経由で行われ、`&Protected` を引数に取ります。`&Protected` を生成できるのは `rb_protect` の thunk だけであり、`raw::call` が実行するクロージャに貸し出されるため、raise は `Err` として戻ってきます。Nupur には C 関数を呼び出す手段がこれしかありません（Nupurは`rb-sys` に依存しておらず、`nupur_sys` は C 関数を再エクスポートしません）。raise が保護なしで行われるのは次の 2 箇所のみであり、どちらも解放すべきリソースを保持していないフレーム上でのみ発生します。
  - メソッドのトランポリンが `Err` を raise するとき（または `break` や `throw` を再開するとき）、および `Init_` が `fatal` を raise するとき（いずれもメソッド内のすべての Rust フレームが返った後）。
  - ラップされたオブジェクトのマークコールバック（`nupur_sys::data_type::Marking::mark`）内で `rb_gc_mark` を呼ぶとき。Ruby のマークスタックを拡張できない場合に `NoMemoryError` を raise することがあります。このコールバックはクリーンアップが必要なものを保持しておらず、どの C 拡張のマーク関数も同じリスクを負っています。
- **panic が C 側に到達しないこと** トランポリンは panic を内部エラーに変換し、C から呼ばれるコールバックは panic を捕捉（`caught::PanicLatch`）して呼び出し元で再開できるようにします。unwindしてはならないコードは `no_unwind` サイトとして扱われ、`--cfg nupur_no_unwind` を付けたリリースビルドによって unwind しないことが証明されます（`rake no_unwind`）。
- **GVL（Global VM Lock）が型として表現されていること** GVL の保持が必要な Ruby の C 関数呼び出しには、保持していることの証明を渡す必要があります。具体的には、対象となる Ruby の値（`nupur_sys::value::Value`、Nupur の `Value` が保持）か、該当する値がない場合は `Ruby` トークンです。どちらも `Send` ではないため、GVL を解放して実行される本体処理には渡せません。`Value` は `nupur_sys` 内部でのみ生成され、`Ruby` トークンは Ruby から呼ばれるエントリポイントで `nupur_sys::entry` だけが生成します。メソッドのトランポリンは `nupur_sys` の非公開関数で、Rust のコードからは呼び出せません。
- **値の状態に対して C が誤った動作をする呼び出しは、ラッパーが断ること** frozen なオブジェクト（C は `FrozenError` のメッセージを呼び出し側の `inspect` で作ります）、`#hash` が呼び出し側の Ruby を走らせてしまう Hash のキー、クラスを持たない hidden なオブジェクト。`nupur_sys` のラッパーが保護の内側で自分で検査し、`Refused` を返します。呼び出し側も、別の経路（machine）も、この検査を省けません。
- **Ruby から隠したオブジェクトは、元のクラスで一度だけ見せること** `nupur_sys::hidden::Hidden` は、誰も持っていないオブジェクトを隠して作り、隠したときのクラスを保持します。`Copy` ではなく、`reveal` で消費され、そのクラスを戻します。`rb_obj_reveal` は `nupur_sys` の外からは呼べないので、ほかにオブジェクトを見せる経路はありません。隠した Hash は、`rb_hash_bulk_insert` が検査なしで埋めてよい Hash です。バイトを書かずに作る String は `nupur_sys::unfilled::UnfilledStr` です。作った時点で隠され、`push` で前から順に書かれ、全バイトを書いたときだけ見せられます。
- **ラップされたオブジェクトが保持するすべての Ruby 値を GC が認識すること** GC はラップされたオブジェクトの Rust データ内部を参照できないため、オブジェクトが生存させ続ける値（たとえばノードが保持するドキュメントなど）はマークコールバックで報告する必要があります。Nupur はそのような値を Rust データ内ではなくスロット（`nupur_sys` 内部の `Root`。外には渡さない）に保持し、Nupur 自身がマークを行います。拡張側でマーク関数を書く必要がないため、マークし忘れが起きません。
- **ラップされたオブジェクトが、そのデータの借用よりも長く生存すること** データには `typed::Typed` ハンドルを通してのみアクセスでき、このハンドルは最後の借用が終わるまでオブジェクトを生存させ続けます。
- **ペイロードが `Send` であること** GVL は Ractor のスレッドを 1 つずつ通しますが、それぞれは別の OS スレッドです。ペイロードは呼び出してきたスレッドで読まれ（`data`、`with`、`with_mut`、embedded 型の `read`）、GC の free を走らせたスレッドで drop されます。`Payload` は `Send` を要求するので、`MutexGuard` のようにスレッドに結びついた型は拒否されます。この制約は、GVL が順番に通すかぎり実害のない型も拒否します。`Rc` や生ポインタがそうで、拡張は生ポインタの代わりにアドレス（`usize`）を持ちます。Ruby の値はどれも `Send` ではないので、ペイロードは型によって値を持てず、保持する値はスロットに置かれます。
- **String はコピーによって読み込まれること** String のスライスが外部へ渡されることはありません。テキストはコピーされたうえで `std` のバリデータによって UTF-8 であることが検証され、String がキャッシュしている coderange は信頼しません。
- **C の整数型変換が1か所に集約されていること**（`nupur_sys::int`） Windows では C の `long` が 32 ビットになるため、変換処理はどちらのビット幅でも機能するよう一箇所に書かれ、両方のビット幅でテストされ、さらに Verus で証明されています（`verus/int.rs`）。
- **拡張機能が Ractor セーフであることを宣言すれば（`rb::method::declare_ractor_safe`）、複数の Ractor から同時にこのレイヤを実行できること** Nupur が Ractor 間で共有するのは、どの Ractor からでも安全に読み取れるデータだけです。デフォルトでは、ラップされたオブジェクトはそれを作成した Ractor の中にとどまります。Ractor 間でオブジェクトを共有したい場合は、その型を共有可能として宣言してください（`TypedType::shareable`）。これには以下の要件・挙動が伴います。
  - `Sync` を実装したペイロードであること
  - スロット内の値がすでに共有可能であること
  - オブジェクトの作成時に自動的に freeze（凍結）されること

  クラスのようにすべての Ractor が共有するオブジェクトの隠し ivar には、共有可能な値しか設定できません（`rb::object::ivar_set`）。

### 型では担保できないこと

ルールの中には型として表現できないものもあります。これらについては型の代わりに `lints/nupur_lints` にある lint が担保しており、レイヤ全体（`rake dylint`）と拡張機能自身に対して実行されます。

- **トークンが Ruby から呼び出される箇所でのみ生成されること** Ruby が GVL を保持した状態でそのコードを呼び出したという事実は呼び出し元に関するものであり、型では表現できません。メソッドのトランポリンは `nupur_sys` の非公開関数なので Ruby だけが呼び出します。`gvl_token_outside_entry` は `run_init` の呼び出しを Ruby が呼び出す `init!` の展開（`Init_*`）の中にとどめ、`nupur_sys::entry::run_init` を Nupur の `run_init` に制限します。
- **Ruby の値が GC のスタックスキャンから見える場所にとどまること** 値は `Copy` であり、スタックスキャンから中身が見えない `Vec` や `Box` の中に入るのを型で拒否することはできません。`ruby_value_on_heap` はバインディング、フィールド、static 変数、式の型を検査して該当するものを検出します。
- **呼び出し側の Ruby が、求められた場所でだけ走ること** それを走らせるラッパー（メソッド呼び出し、yield、定義が起こすフック（`inherited`、`method_added`、`const_added`）、名前で読み込むエンコーディング、スレッドで期限の来た割り込み）は、`nupur_sys::raising::runs_ruby` という 1 つのモジュールにあります。`runs_callers_ruby` が、その呼び出しと、その上にあるレイヤの関数の呼び出しをすべて名指しし、各呼び出しは理由を書いた `allow` を持ちます（拡張は定義について 1 回だけ allow します。`init` か、定義を分けた関数を収めるモジュールに書きます）。
- **そのような呼び出しをまたいでガードを持たないこと** 呼び出し側の Ruby が拡張に呼び戻し、借用やロックを再び取ると、panic かデッドロックになります。`guard_across_ruby` は、そこで生きている `RefCell` の借用、`Mutex` や `RwLock` のガード、拡張が名指しした型（`dylint.toml` の `guard_types`）を報告します。GVL を解放する呼び出し（`gvl::without_gvl`）も同じに扱います。解放している間に、同じ Ractor のほかのスレッドが呼び込んでくるためです。
- **raise がデストラクタを飛ばさないこと** 保護された呼び出しの中で raise が起きると、そのクロージャから `longjmp` で抜けるため、そこで作ったデストラクタを持つ値は drop されません。これはリークにとどまらず未定義動作です。型ではこれを拒否できないので `nupur_sys::protect::call` は `unsafe` であり、レイヤがそこに渡すクロージャや、そのトークン（`&Protected`）を取る関数の中でそのような値を作ると `drop_in_protected_call` が報告します。中身を読めないものを渡した呼び出しも報告します。
- **`nupur_sys` 自体のコードがレイヤのルールを守ること** `nupur_sys` は `rb-sys` を直接参照できる唯一のクレートであるため、その内部では例外（raise）、GVL、整数型に関するルールが lint としてチェックされます（`raising_call_outside_protect`、`ffi_without_gvl_proof`、`c_integer_outside_int`）。どの C 関数が raise し得るかは、Ruby の C API の調査結果に基づくテーブルで管理されています。

拡張機能側でも独自のルールを守る必要があります。GVL を解放して実行される本体処理の中で Ruby を実行しないこと、求められていないのに呼び出し元の Ruby を実行しないこと、そして Ractor セーフな拡張機能自身の状態が Ractor 間で安全であることが挙げられます。`src/lib.rs` にこれらのルールとそれぞれの検証手段がまとめられているため、レイヤを導入する前に読んでおいてください。

## 拡張機能の書き方

メソッドは GVL のトークン（`&Ruby`）を引数に取り、その値またはそれを包む `Result` を返す Rust 関数として書き、`method!` マクロや `function!` マクロでトランポリンにラップします。`init!` が作る `Init_` は 2 つの関数を実行します。実行中の Ruby を検証する関数（拒否された場合は `LoadError` になる）と、定義を行う関数です。以下はリポジトリの `test/ext/src/lib.rs` にあるテスト用拡張機能から不要部分を省いた抜粋です。

```rust
use nupur::rb::{prelude::*, Error, ExceptionClass, RbConst, Ruby, Value};
use nupur::function;

static INTERNAL: RbConst<ExceptionClass> = RbConst::new();

fn echo(_: &Ruby, v: Value) -> Value {
    v
}

fn check(ruby: &Ruby) -> Result<(), Error> {
    nupur::abi::check_running_api("nupur_test", "rake nupur:spec")?;
    nupur::abi::check_raise_state(ruby)
}

fn init(ruby: &Ruby) -> Result<(), Error> {
    let m = ruby.define_module("NupurTest")?;
    let internal = m.define_error("InternalError", ruby.exception_exception())?;
    INTERNAL.set(internal)?;
    nupur::rb::error::INTERNAL_ERROR.set(internal)?;
    m.define_module_function("echo", function!(echo, 1))?;
    Ok(())
}

nupur::init!(Init_nupur_test, check, init);
```

このテスト用拡張機能では、他にもスロットを持つオブジェクトのラップ（`TypedType`、`Birth`）、引数やキーワード引数の読み取り（`args`）、Hash の走査、String の読み込み、GVL を解放した状態での本体処理の実行も行っています。

拡張機能自身のビルド設定で把握しておくべき点が 3 つあります。


- `rb::Error` は小さい型です（48 バイト）。そのため `Result<_, Error>` のために拡張機能の `clippy.toml` で `large-error-threshold` を設定する必要はありません。固定文面のエラーは何も割り当てません。書式つきメッセージのバイト列は Rust のヒープに置かれ、その確保は失敗し得ます。失敗した場合、そのエラーは `NoMemoryError` に置き換わり、プロセスが abort することはありません。
- Nupur のテスト用拡張機能と同様に、プロファイルは `panic = "unwind"` でビルドします。`abort` にすると、メソッド内でパニックが起きた際に `Ruby` 側へ内部エラーとして伝わらず、ホストプロセスごと終了してしまいます。依存クレートのプロファイル設定は適用されないため、Nupur 側でこの設定を強制することはできません。この設定がない場合、Nupur はコンパイルを拒否します。
- Nupur の lint を `allow` する記述は `cfg_attr(dylint_lib = "nupur_lints", ...)` の配下に置かれるため、拡張機能の `Cargo.toml` にその cfg を登録しておかないと、`allow` を書くたびに警告が出ます:
  `[lints.rust] unexpected_cfgs = { level = "warn", check-cfg = ['cfg(dylint_lib, values(any()))'] }`
  lint は拡張機能のワークスペースから `cargo dylint --path <nupur>/lints --pattern nupur_lints --no-deps` で実行します。ワークスペースの `dylint.toml` に `[nupur_lints]` テーブルを設けると、他のクレートも lint 対象に含まれている場合に、拡張機能のクレート、Ruby に依存しないクレート、および独自の `no-unwind` ガードを指定できます（`lints/nupur_lints/README.md` 参照）。

渡されたオブジェクトのメソッドを拡張機能側から呼び出す場合（たとえば JSON ジェネレータが `to_json` を呼ぶ場合）は `rb::call` を通じて行います。そのモジュールドキュメントには、呼び出しを安全に保つための唯一のルールが記載されています。すなわち、「呼び出し先によって無効化され得るものを、呼び出しをまたいで保持しないこと」です。

## Magnus との比較

Nupur は Magnus の代替としてMakiriに導入されたものです。そのため`Value`、`RString`、`Error`、`method!` など多くの名称を引き継いでいます。ここでの比較対象は、2026 年 10 月に置き換えられるまで Makiri が使用していた Magnus 0.8.2 です。

Magnus は Ruby の C API の大半を網羅する汎用バインディングです。これに対し、Nupur は拡張機能が使用する C 関数と型のみを対象としています。Magnus を導入する場合、拡張機能が必要とする数十の機能のために、その内部実装全体とそこに含まれる `unsafe` を信頼することになります。一方、Nupur では信頼の対象は Nupur が選定して契約を定義した C 関数に限られます。

安全性における両者の違いは以下の通りです。

|  | Magnus | Nupur |
| --- | --- | --- |
| raise し得る C 呼び出し | 多くが `protect` 下で実行されるが、どれが raise し得るかは実装者の判断に委ねられており、利用者が検証できない | それぞれが保護トークンを引数に取るラッパーになっており、`rb_protect` 外では呼べない。どれが raise し得るかは Ruby の C API 調査に基づくテーブルで管理される |
| メソッド内のパニック | `fatal` として raise され（Magnus #118）、発生箇所で捕捉（rescue）できない | 拡張機能固有の内部エラー（ホスト側で名前を指定して rescue できる `Exception`）として raise される |
| 引数 | 呼び出し元が再定義できる Ruby コード（`to_str` / `to_int`）によって変換される | 変換されない。メソッドは `Value` を受け取って型を検査し、`RString` や `i64` を直接受け取るメソッドはコンパイルできない |
| ラップされたオブジェクト内の Ruby の値 | 利用者がマーク関数を記述する。値は `Vec` やフィールド内に置ける（ヒープ用には `BoxValue` がある） | 固定スロットに一度だけ書き込まれ、Nupur がマークする。ペイロードは Ruby の値を保持せず、ヒープ上の値は lint で拒否される |
| ラップされたオブジェクトのデータの借用 | 借用した `&T` が、オプティマイザによってドロップされた `Value` より長く生存し、解放済みメモリを指す可能性があった（Magnus #131, #101） | 最後の借用が終わるまで GC からオブジェクトを見え続ける状態に保つ `Typed` ハンドル経由で借用する |
| String のバイト列 | `RString::as_slice` が貸し出し、Ruby の実行中も保持できる | コピーして取り出すか、何も変更できない間だけクロージャに貸し出す（クロージャが `Send` で Ruby を実行しないか、String が凍結済みか呼び出し中ロックされている）。スライスを作るのは `nupur_sys` だけ |
| GVL | `Ruby::get()` により実行時に検査される | Ruby の値（または値がない場合はトークン）が保持の証明となる。トークンは Ruby からのエントリポイントでのみ作られ、どちらも `Send` ではないため、GVL 解放中の本体処理には渡らない |
| 生の `VALUE` | `rb-sys` フィーチャ経由で利用可能（`AsRawValue`、`FromRawValue`） | Nupur からは到達不可（`nupur_sys` は `VALUE` を再エクスポートしない） |


Magnus の方が記述は容易です。引数や戻り値を自動で変換してくれ、ハンドルは `Copy` であり、Ruby の API もはるかに多く網羅しており、公開クレートでもあります。Nupur はこれらをあえて手放しています。間違いやすい書き方は不可能にするか、最も手間のかかる書き方になるように設計されているためです。Nupur は crates.io には公開されていません。拡張機能側がタグ付きリリースのコピーを自身のツリーに取り込み、パス依存クレートとしてビルドします。


## 構成（Layout）

| Nupur | 含まれるもの |
| --- | --- |
| `rb` | `Value` とクラス検査済みハンドル、`Error`、`method!` / `function!` トランポリン、クラスやモジュールの定義。任意のオブジェクトの公開メソッドを呼び出す `rb::call` |
| `typed` | TypedData。Rust ペイロードの Ruby オブジェクトとしてのラップ、スロットと GC コールバック、GC に報告するメモリ量 |
| `gvl` | GVL を解放した状態での本体処理の実行（`without_gvl`）、または Ruby からスレッドを戻すよう求められたときに停止する処理（`without_gvl_cancellable`。本体処理が `Cancel` に問い合わせる）。中断を求められても何も起きなかった場合、再度本体処理を行う。 |
| `build` | Array、Hash、数値、Symbol、UTF-8 String の生成 |
| `machine` | それらを、手順の列（プログラム）から 1 回の保護呼び出しでまとめて生成（`Machine`、`Program`、`Op`）。データ形式のパーサー向け。不安定で、`machine` フィーチャを有効にしたときだけ使えます |
| `string`, `encoding`, `utf8_copy` | String のコピー読み込み（UTF-8 検証済みの `read_utf8` またはバイト列の `read_bytes`）。UTF-8 String の生成（有効とされたテキストの `utf8_str`（`&str` を受け取る）または呼び出し側が UTF-8 とみなすバイト列の `utf8_str_trusting`）、および ASCII-8BIT 文字列（`binary_str`）。エンコーディング |
| `args`, `hash` | メソッド引数の読み取り、および宣言済みキーワード引数の読み取り（`Kwargs::only`、それ以外は拒否）。Hash の走査 |
| `describe`, `msg` | 呼び出しやメモリ確保を伴わずに Ruby の値を例外メッセージへ書き込む機能 |
| `abi` | バイナリが実行中の Ruby に前提とする事項と、そのロード時チェック |
| `caught`, `no_unwind` | C 境界でのパニック捕捉。アンワインドしてはならない処理本体 |
| `stack`, `table`, `inject` | ネイティブスタックのチェック、非公開の整数キーテーブル、OOM 注入フック |

`raw`（保護された呼び出し）、`int`（`nupur_sys::int` の再エクスポート）、および `cname` はクレート非公開です。

| `nupur_sys` | 含まれるもの |
| --- | --- |
| `protect` | `rb_protect` の thunk、`Protected` トークン、`$!`、保留中の非局所脱出（non-local exit） |
| `raising` | raise し得る C 呼び出し。それぞれ `&Protected` を受け取る。呼び出しの前提の持ち方で分ける: `total`（型がすべて）、`guarded`（ラッパーが状態を検査し `Refused` を返す）、`runs_ruby`（呼び出し側の Ruby が走る）、`contract`（`unsafe`。crate 内に閉じ、契約を持つ一つの型だけが呼ぶ） |
| `non_raising` | raise しない C 呼び出し。それぞれ値またはトークンを受け取る。何についてのものかで分ける: トークン自身の呼び出し、ヒープオブジェクトのヘッダ、値の種類（`reads`、`inline`）、エンコーディング、クラスのグローバル、GC コールバック |
| `kind` | 値の種類（`Str`、`Ary`、`Cls` など）。一度だけ証明される。`Id`、`Enc` も |
| `state` | `Refused`: ラッパーが呼び出しをしなかった理由 |
| `hidden` | `Hidden`: 一度だけ見せるまで Ruby から隠したオブジェクト。`Table`: 隠したままの Hash |
| `typed` | TypedData オブジェクト全体: ペイロードのエンベロープとスロット、GC コールバック、`DataCls`、オブジェクトを作る唯一の道（`TypedKind`、`EmbeddedKind`）、データを読むハンドル（`Obj`、`Fresh`、`HiddenObj`） |
| `value` | `Value`、トークン `Ruby`（スロットの `Root` は crate 内に閉じており、スロットは `typed::Obj` を通して読む） |
| `bytes` | 文字列のバイト列を、変更されない間だけクロージャに貸し出す。クロージャ内で Ruby を使わない（`with_bytes`）、凍結済み（`with_frozen_bytes`）、ロック済み（`LockedStr::lend`）のいずれか。文字列のスライスを作る唯一の場所 |
| `rooted` | プロセスの終わりまで GC のルートとして保持される値（`Rooted`）。どの Ractor からも読める種類（`Shareable`: クラスまたはモジュール）に限る |
| `ivar` | 隠しインスタンス変数の名前。intern する時点で検査する（`HiddenIvar`、`OwnedIvar`） |
| `unfilled` | `UnfilledStr`: 隠したまま前から順にバイトを書き、全バイトを書き終えて初めて見せる UTF-8 文字列 |
| `value_stack` | machine の値スタック（`Stack`、`Frame`）。ネイティブスタック上の小さなバッファと、その先の専用の隠し Array |
| `c_args` | C の呼び出しがポインタと長さで取るもの: 値、バイト列、名前、メソッドの関数 |
| `data_type` | TypedData 型の `rb_data_type_t`、そのフラグとコールバック表（`typed` が使う） |
| `entry` | Ruby が呼び出す入口: メソッドのトランポリン（`Fixed`、`Argv`）と `Init_` の本体（`run_init`）。GVL のトークンを作り、失敗を raise する唯一の場所 |
| `int` | C の整数型と Rust の各ビット幅との変換 |
| `no_unwind` | アンワインドしてはならない各処理本体のガード（Nupur が再エクスポート） |

## 機能（Features）と依存関係

Nupur が依存するのは `nupur_sys` のみです。また `nupur_sys` が依存するのも `rb-sys` のみです。拡張機能は `rb_*` シンボルをすでに提供する Ruby プロセスにロードされるため、`rb-sys` は `link-ruby` 無効で使われます。フィーチャは 2 つあり、どちらも拡張機能が指定しない限り無効です。

- `alloc-inject` は OOM 注入フックを組み込みます。拡張機能自身の `alloc-inject` を有効にすると、このフィーチャが有効になり、`nupur_sys` の同フィーチャも有効になります。
- `machine` は `machine` モジュールを組み込みます。このモジュールは不安定です。今のところ使っている拡張機能は 1 つ（JSON パーサー）だけで、その手順がどのパーサーにも通用するとはまだ言えません。そのため、パッチリリースを含むどのリリースでも変更または削除されることがあります。レイヤの検査は、このフィーチャを有効にして実行します。


## テスト

```bash
cargo test -p nupur -p nupur_sys --all-features
bundle exec rake nupur:spec
bundle exec rake no_unwind
bundle exec rake unsafe:boundaries
bundle exec rake oom
bundle exec rake miri    # nightly と miri コンポーネントが必要
```

`rake nupur:spec` はテスト用拡張機能（リポジトリの `test/ext`、このレイヤ上にわずかなメソッドを載せただけのもの）をビルドし、その隣にあるスペック（`test/spec`）を実行します。テストの対象は、メソッド内、GVL 解放処理の下、および Hash 走査中のパニック、ブロックからの脱出、GC とコンパクション下でのスロット、検証済み String の読み込みなどです。CI では Linux と macOS 上で実行されます。

`nupur_sys` の compile-fail ドキュメントテストは、そのトークンや値をクレート外で生成できないことを示します。各テストが指定するエラーを検査できるのは nightly 版の rustdoc のみであるため、`rake rust:compile_fail` が nightly 環境でこれらを実行します。

`rake no_unwind` は `--cfg nupur_no_unwind` を付けてテスト用拡張機能をリリースビルドし、どの `no_unwind` サイトもアンワインドできないこと、さらに比較対象となるコントロールサイトが引き続き検出されることを確認します。サイトが証明されるのは拡張機能がそのサイトをリンクしている場合のみであるため、開発ビルドでまず、レイヤが宣言するすべてのサイトをリンクしているかを確認します。`rake unsafe:boundaries` は各ファイルの `unsafe` の出現回数と `#![forbid(unsafe_code)]` の有無を、`script/check_unsafe_boundaries.rb` 内のテーブルと照合します（`rake unsafe:fix` でテーブルを書き換えます）。これらはいずれも CI 上の Linux で実行されます。

`rake miri` は、Ruby を必要としない unsafe を含むコードを Miri で実行します。Miri は、実機での実行では見逃される未定義動作を検出します。対象は検査付きの UTF-8 コピーと、マシンのスタック（`nupur_sys::value_stack`）です。後者のテストでは Array の代わりに、拡張のたびに場所が動くヒープ上のバッファを使います。

`rake oom` はレイヤの OOM 掃引です。`alloc-inject` を付けたテスト用拡張機能を専用のビルドディレクトリに作り、レイヤのメモリを確保する C 呼び出しと、失敗しうる String のヒープコピーを、1 つずつ順に失敗させます。値の構築、String の読み取りと生成、オブジェクトのラップ、Hash の走査、yield、エラーメッセージの組み立て、メソッド呼び出しのシナリオを使います（`script/check_oom.rb`）。失敗はすべて `NoMemoryError` として現れ（ただしエラーメッセージの組み立てはエラー処理の途中で動くため raise できず、代わりに `"error"` を返します）、Ruby から届くオブジェクトはすべて動作し、同じシナリオを再実行すれば元の結果になる必要があります。失敗させるのは、ウォームアップの実行後の定常状態での呼び出しです。初回の実行だけが行う呼び出し（ID のインターン、定数の検索など）は失敗させません。拡張機能は同じフック（`inject::install`）で自分のコードを掃引できます。`test/ext/src/oom.rs` が例です。
