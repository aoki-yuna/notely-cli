# aoki-notes-cli

Companion command-line tool for [Aoki Notes](https://github.com/aoki-yuna/aoki-notes), written in Rust.

It works directly on the JSON backup exported from the Android app, so you can search, add, organize, and export your notes from the terminal, then import the same file back into the app. No server, no account, one file.

## Install

```bash
cargo install --git https://github.com/aoki-yuna/aoki-notes-cli
```

Or build from source:

```bash
git clone https://github.com/aoki-yuna/aoki-notes-cli
cd aoki-notes-cli
cargo build --release
```

## Usage

Point `--db` at your backup file (or set `AOKI_NOTES_DB`). A missing file starts as an empty library.

```bash
export AOKI_NOTES_DB=~/aoki-notes-backup.json

aoki-notes list                          # pinned first, then newest
aoki-notes list --folder Travel --tag food
aoki-notes search fukuoka                # titles, bodies, and tags
aoki-notes show 3                        # print as Markdown with front matter
aoki-notes add --title "Ideas" --folder Work --tags dev,rust --file ideas.md
echo "quick thought" | aoki-notes add --title "Quick thought"
aoki-notes pin 3
aoki-notes archive 3
aoki-notes folders
aoki-notes tags
aoki-notes stats
```

### Markdown export and import

Export every note as a Markdown file with YAML front matter, ready for any static site generator or plain-text workflow:

```bash
aoki-notes export-md ./notes
# ./notes/1-trip-to-fukuoka.md
```

Import a directory of Markdown files back into the library. Front matter (`title`, `folder`, `tags`) is honored:

```bash
aoki-notes import-md ./notes
```

## How it works

The backup format is shared with the Android app:

```json
{
  "app": "aoki-notes",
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

aoki-notes-cli は、Android アプリ Aoki Notes の JSON バックアップをターミナルから検索・編集・エクスポートできる Rust 製のコンパニオンツールです。Markdown 形式での一括エクスポートとインポートにも対応しています。

## License

[MIT](LICENSE)
