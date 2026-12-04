# presenter-kit

Приложение докладчика для macOS: открывает доклад (Keynote `.key`, PowerPoint
`.pptx`, PDF, в том числе Beamer с заметками, HTML: экспорт Slidev или любая
страница), показывает слайды на проекторе, а докладчику — текущий и
следующий слайд, заметки и таймер. Программа трека: несколько докладов по
времени и заставка между ними: картинки организаторов по очереди с
настраиваемым интервалом и карточка «Далее». Когда время на вопросы
истекает, экран зала сам переключается на заставку.

## Установка на другой Mac

Всё, что нужно сборке помимо стандартных реестров (npm, crates.io), лежит в
этом репозитории (`vendor/`): Pdfium для PDF, V8 для диаграмм, конвертер
PPTX. Ставить отдельно ничего, кроме инструментов ниже, не нужно.

### 1. Инструменты (один раз)

```sh
# компилятор и линкер Apple
xcode-select --install

# Rust: нужная версия поставится сама при первой сборке (rust-toolchain.toml)
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y
source "$HOME/.cargo/env"

# Node.js 22 или новее — любым способом, например:
brew install node@22        # или nvm install (версия в .nvmrc)
```

Проверка: `xcode-select -p`, `cargo --version`, `node --version` (≥ 22).

### 2. Сборка приложения

```sh
git clone https://github.com/ihatiko/conference-kit.git
cd conference-kit
npm ci
npm run tauri build
```

Первая сборка идёт 5–15 минут. Результат:

- `src-tauri/target/release/bundle/macos/presenter-kit.app` — само приложение;
- `src-tauri/target/release/bundle/dmg/presenter-kit_*.dmg` — образ для раздачи.

### 3. Установка

```sh
cp -R src-tauri/target/release/bundle/macos/presenter-kit.app /Applications/
open /Applications/presenter-kit.app
```

Приложение не подписано сертификатом Apple. Собранное на этом же Mac оно
открывается сразу. Если `.app` или `.dmg` скопирован с другого Mac, macOS
скажет, что не может проверить разработчика; один раз снимите карантин:

```sh
xattr -dr com.apple.quarantine /Applications/presenter-kit.app
```

### Что нужно от системы

- macOS 13 или новее (так задано в `tauri.conf.json`), Apple Silicon или Intel.
- Keynote не обязателен: `.key` рисуется собственным рендером. Только если
  файл не удаётся разобрать, приложение само экспортирует его через
  Keynote — тогда Keynote нужен.
- Шрифты докладов берутся из системы: если в докладе шрифт, которого нет
  на этом Mac, установите его (как и для самого Keynote).

## Разработка

```sh
npm run tauri dev           # приложение с перезагрузкой при правках
npm test                    # тесты фронтенда (vitest)
npx tsc --noEmit            # типы
cd src-tauri
cargo test --lib            # тесты Rust
cargo clippy --all-targets  # линтер
```

Прогон по папке настоящих докладов (они в репозиторий не входят):

```sh
cd src-tauri
DECKS=~/talks cargo test --release --lib every_deck_in -- --ignored --nocapture
```

E2E в настоящем окне приложения:

```sh
npm run test:e2e:build
E2E_DECKS=~/talks E2E_SHOTS=/tmp/shots npx wdio run e2e/wdio.conf.js --spec e2e/specs/real-decks.spec.js
```

Решения по устройству — в `docs/superpowers/specs/`.

## Что лежит в `vendor/`

| Папка | Что | Зачем |
|---|---|---|
| `vendor/pdfium` | Pdfium (arm64, x64) | рендер PDF; кладётся внутрь `.app` |
| `vendor/rusty_v8` | V8 (arm64, x64) | диаграммы Keynote/PPTX; сборка берёт отсюда, не из сети (`src-tauri/.cargo/config.toml`) |
| `vendor/pptx2html-core` | конвертер PPTX, MIT | был только на GitHub у автора; копия, чтобы сборка не зависела от его репозитория |
