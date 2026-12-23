# notely-cli

Companion command-line tool for [Notely](https://github.com/aoki-yuna/notely), written in Rust.

It works directly on the JSON backup exported from the Android app, so you can search, add, organize, and export your notes from the terminal, then import the same file back into the app. No server, no account, one file.

## Install

```bash
cargo install --git https://github.com/aoki-yuna/notely-cli
```

Or build from source:

```bash
git clone https://github.com/aoki-yuna/notely-cli
cd notely-cli
cargo build --release
```

## Usage

Point `--db` at your backup file (or set `NOTELY_DB`). A missing file starts as an empty library.

```bash
export NOTELY_DB=~/notely-backup.json

notely list                          # pinned first, then newest
notely list --folder Travel --tag food
notely search fukuoka                # titles, bodies, and tags
notely show 3                        # print as Markdown with front matter
notely add --title "Ideas" --folder Work --tags dev,rust --file ideas.md
echo "quick thought" | notely add --title "Quick thought"
notely pin 3
notely archive 3
notely folders
notely tags
notely stats
```

### Markdown export and import

Export every note as a Markdown file with YAML front matter, ready for any static site generator or plain-text workflow:

```bash
notely export-md ./notes
# ./notes/1-trip-to-fukuoka.md
```

Import a directory of Markdown files back into the library. Front matter (`title`, `folder`, `tags`) is honored:

```bash
notely import-md ./notes
```

## How it works

The backup format is shared with the Android app:

```json
{
  "app": "notely",
  "version": 1,
  "folders": [{ "id": 1, "name": "Travel" }],
  "notes": [
    {
      "id": 1,
      "title": "Trip to Fukuoka",
      "body": "# Plan\n- ramen",
      "folderId": 1,
      "tags": ["travel", "food"],
      "pinned": true,
      "archived": false,
      "createdAt": 1766534400000,
      "updatedAt": 1766534400000
    }
  ]
}
```

Writes are atomic (serialize to a temp file, then rename), so an interrupted command cannot corrupt your backup.

## Development

```bash
cargo test
cargo clippy --all-targets -- -D warnings
cargo fmt
```

CI runs formatting, Clippy with warnings denied, the test suite, and a release build on every push.

## 日本語

notely-cli は、Android アプリ Notely の JSON バックアップをターミナルから検索・編集・エクスポートできる Rust 製のコンパニオンツールです。Markdown 形式での一括エクスポートとインポートにも対応しています。

## License

[MIT](LICENSE)
