<p align="center">
  <a href="https://github.com/razelol1337/Lumina/releases/tag/v1.0.0-beta">
    <img src="banner.png" alt="Lumina — открытый бета-тест" width="100%">
  </a>
</p>

# Lumina

**English** | [Русский](#русский)

Lumina is a lightweight desktop browser for Windows with a glass-style interface, built in Rust on top of the system WebView2 (Chromium) engine.

---

## English

### Features

#### Interface
- **Glass design** — translucent panels, blur, animated background and custom window title bar.
- **Themes** — dark, light or follow Windows; switcher for the whole browser.
- **Focus mode** — hides all browser chrome and leaves only the page (`Ctrl+Shift+F`, `Esc` to exit).
- **Vertical tabs** — a full-height tab panel on the left for many open pages (`Ctrl+Shift+E`).
- **Bookmarks bar** — a bookmarks strip under the address bar (`Ctrl+Shift+B`); shown in the sidebar in vertical-tabs mode.
- **Tab hover previews** — live thumbnails when hovering over tabs.
- **Animations control** — disable interface animations, the launch splash and cursor glare for maximum performance.

#### Browsing
- **Tabs** — create, close, switch, search across open tabs (`Ctrl+Shift+A`), incognito tabs (`Ctrl+Shift+N`); drag and drop to reorder, pin important tabs, and background tabs go to sleep automatically to save memory.
- **Incognito** — history, cookies and passwords of an incognito tab are not saved.
- **Address bar** — search or URL, suggestions from history and bookmarks.
- **Navigation** — back, forward, reload, page zoom (`Ctrl+ + / - / 0`), find on page (`Ctrl+F`).
- **Reader mode** — clean reading view with adjustable font size (`Ctrl+Shift+R`).
- **Video resume** — remembers the playback position and offers to continue videos from where you stopped.
- **YouTube / HTML5 fullscreen** — pressing `F` or the fullscreen button expands the whole Lumina window and hides the toolbar, restoring the maximized window on exit.
- **Ad blocking** — built-in content blocker, toggleable from the menu.
- **Downloads** — download tracking, history panel with progress, open file, show in folder, cancel and retry.
- **History** — searchable history panel and history clearing.
- **Bookmarks** — star button (`Ctrl+D`), bar and panel, clear bookmarks.

#### Privacy and security
- **Password manager** — save and autofill logins and passwords, built-in strong password generator, strength check and warnings about weak or reused passwords; storage is encrypted with Windows DPAPI (`passwords.json`), disabled in incognito.
- **Cookie manager** — view, search, add, delete and import cookies, including `cookies.txt` (Netscape) and JSON.
- **Data import** — bookmarks, history and cookies from Chrome, Edge, Yandex, Opera, Brave, Vivaldi, Chromium and Firefox.
- **Data export** — bookmarks (HTML + JSON), history (JSON) and cookies (JSON) to the `Lumina Export` folder in Downloads.
- **Profile sync** — export the whole profile to a single ZIP (settings, bookmarks, history, downloads, session, passwords, extension list) and import it on another PC.

#### Extensions
- **Chromium extensions** — install from an unpacked folder (`manifest.json`) or a `.crx` / `.zip` package, enable, disable and remove extensions.
- Works in normal tabs; extensions are disabled in incognito. Some extensions that replace the start page or browser chrome may be limited by WebView2.

#### System integration
- **Default browser** — registers Lumina in Windows and opens the "Default apps" settings page; links from other apps open as Lumina tabs.
- **Single instance** — if Lumina is already running, links are handed over to the existing window instead of launching a second browser.
- **Command line** — `Lumina.exe "<url>"` opens `http(s)://`, `www.` and local `.html` files.
- **Start with Windows** — optional autostart on sign-in.
- **System tray** — closing the window keeps Lumina in the tray; right-click the tray icon to hide or reopen the window or quit (can be disabled); optional launch minimized to tray.
- **WebView2 check** — on startup Lumina verifies that Microsoft Edge WebView2 Runtime is installed and explains how to get it if not.
- **Session restore** — reopens tabs from the previous session on startup (settings and incognito tabs are never restored).
- **New version notifications** — automatic daily check on GitHub; banner in the menu, popup toast, dot on the menu button, or muted; the “What’s new” page shows the release notes.
- **Refreshing start page** — custom greeting, search engine choice and 12/24-hour clock.

#### Keyboard shortcuts
| Shortcut | Action |
|---|---|
| `Ctrl+T` | New tab |
| `Ctrl+W` / middle click | Close tab |
| `Ctrl+Tab` / `Ctrl+Shift+Tab` | Next / previous tab |
| `Ctrl+L` / `Alt+D` | Focus address bar |
| `Ctrl+R` / `F5` | Reload |
| `Ctrl+D` | Add bookmark |
| `Ctrl+H` | History |
| `Ctrl+J` | Downloads |
| `Ctrl+Shift+K` | Cookie manager |
| `Ctrl+Shift+F` | Focus mode |
| `Ctrl+,` | Settings |
| `F1` | Hotkey cheat sheet |
| `Esc` | Close menu / panel / exit focus mode |
| `Ctrl+F` | Find on page |
| `Ctrl+Shift+N` | New incognito tab |
| `Ctrl+Shift+A` | Search open tabs |
| `Ctrl+Shift+E` | Vertical tabs |
| `Ctrl+Shift+R` | Reader mode |
| `Ctrl+ + / − / 0` | Zoom in / out / reset |

All shortcuts except system-reserved ones can be rebound in Settings → More → Hotkeys.

### Installation

1. Install **Microsoft Edge WebView2 Runtime** (included in Windows 11 and most Windows 10 systems).
2. Put `Lumina.exe` and `WebView2Loader.dll` in one folder and run `Lumina.exe`.
3. Optional: Settings → Browser → **Make Lumina default browser**, then confirm in Windows.

User data (config, history, bookmarks, passwords, session, extensions) is stored locally in `%LOCALAPPDATA%\Lumina`. No telemetry, no cloud sync.

### Build from source

Requirements: Windows 10/11 x64, Rust toolchain (edition 2024), MSVC Build Tools and Windows SDK.

```powershell
powershell -ExecutionPolicy Bypass -File build.ps1
```

or `cargo build --release --manifest-path glass_src/Cargo.toml`. The result is `glass_src/target/release/Lumina.exe`.

---

## Русский

Lumina — лёгкий десктопный браузер для Windows со стеклянным интерфейсом, написанный на Rust и работающий на системном движке WebView2 (Chromium).

### Возможности

#### Интерфейс
- **Стеклянный дизайн** — полупрозрачные панели, размытие, анимированный фон и своя панель заголовка окна.
- **Темы** — тёмная, светлая или автоматически как в Windows; применяется ко всему браузеру сразу.
- **Режим фокуса** — скрывает весь интерфейс браузера, оставляя только страницу (`Ctrl+Shift+F`, выход по `Esc`).
- **Вертикальные вкладки** — панель вкладок слева на всю высоту окна для большого числа страниц (`Ctrl+Shift+E`).
- **Панель закладок** — полоса закладок под адресной строкой (`Ctrl+Shift+B`); в режиме вертикальных вкладок закладки показываются в боковой панели.
- **Превью вкладок** — миниатюры страниц при наведении на вкладку.
- **Настройка анимаций** — можно отключить анимации интерфейса, анимацию запуска окна и блики за курсором для максимальной производительности.

#### Просмотр сайтов
- **Вкладки** — создание, закрытие, переключение, поиск среди открытых вкладок (`Ctrl+Shift+A`), вкладки инкогнито (`Ctrl+Shift+N`); перетаскивание для смены порядка, закрепление важных вкладок, а фоновые вкладки автоматически засыпают для экономии памяти.
- **Инкогнито** — история, Cookie и пароли вкладок инкогнито не сохраняются.
- **Адресная строка** — поиск или адрес сайта, подсказки из истории и закладок.
- **Навигация** — назад, вперёд, обновление страницы, масштаб (`Ctrl+ + / - / 0`), поиск по странице (`Ctrl+F`).
- **Режим чтения** — чистый вид статьи с настраиваемым размером шрифта (`Ctrl+Shift+R`).
- **Продолжение видео** — запоминает позицию просмотра и предлагает досмотреть видео с того же места.
- **Полноэкранный режим YouTube / HTML5** — клавиша `F` или кнопка полного экрана разворачивает всё окно Lumina на весь экран и скрывает панель, а при выходе возвращает развёрнутое окно.
- **Блокировка рекламы** — встроенный блокировщик контента, включается из меню.
- **Загрузки** — отслеживание скачиваний, панель загрузок с прогрессом, открытие файла, «показать в папке», отмена и повтор.
- **История** — поиск по истории и очистка истории.
- **Закладки** — добавление звёздочкой (`Ctrl+D`), панель закладок, поиск и очистка закладок.

#### Приватность и безопасность
- **Менеджер паролей** — сохранение и автозаполнение логинов и паролей, встроенный генератор надёжных паролей, проверка стойкости и предупреждения о простых или повторяющихся паролях; хранение шифруется средствами Windows DPAPI (`passwords.json`), в инкогнито отключено.
- **Менеджер Cookie** — просмотр, поиск, добавление, удаление и импорт Cookie, включая `cookies.txt` (формат Netscape) и JSON.
- **Импорт данных** — закладки, история и Cookie из Chrome, Edge, Яндекса, Opera, Brave, Vivaldi, Chromium и Firefox.
- **Экспорт данных** — закладки (HTML + JSON), история (JSON) и Cookie (JSON) в папку `Lumina Export` в «Загрузках».
- **Синхронизация профиля** — экспорт всего профиля в один ZIP (настройки, закладки, история, загрузки, сессия, пароли, список расширений) и импорт на другом компьютере.

#### Расширения
- **Chromium-расширения** — установка из распакованной папки (`manifest.json`) или файла `.crx` / `.zip`, включение, отключение и удаление.
- Работают в обычных вкладках; в инкогнито расширения отключены. Некоторые расширения, меняющие стартовую страницу или панель браузера, могут работать не полностью из-за ограничений WebView2.

#### Интеграция с Windows
- **Браузер по умолчанию** — Lumina регистрирует себя в системе и открывает раздел «Приложения по умолчанию»; ссылки из других программ открываются вкладками Lumina.
- **Один экземпляр** — если Lumina уже запущена, ссылка передаётся в существующее окно, а не открывается второй браузер.
- **Командная строка** — `Lumina.exe "<ссылка>"` открывает `http(s)://`, адреса с `www.` и локальные файлы `.html`.
- **Запуск при старте Windows** — автоматический запуск при входе в систему.
- **Системный трей** — закрытие окна оставляет Lumina в трее; правый клик по значку в трее позволяет скрыть или открыть окно либо выйти (можно отключить); есть запуск свёрнутой в трей.
- **Проверка WebView2** — при запуске Lumina проверяет наличие Microsoft Edge WebView2 Runtime и подсказывает, как его установить, если его нет.
- **Восстановление вкладок** — при запуске открываются вкладки прошлой сессии (вкладки настроек и инкогнито не восстанавливаются).
- **Уведомления о новой версии** — автоматическая проверка на GitHub раз в сутки; баннер в меню, всплывающее уведомление, точка на кнопке меню или без уведомлений; страница «Что нового» показывает список изменений.
- **Стартовая страница** — приветствие по имени, выбор поисковой системы, формат часов 12/24.

#### Горячие клавиши
| Сочетание | Действие |
|---|---|
| `Ctrl+T` | Новая вкладка |
| `Ctrl+W` / средняя кнопка | Закрыть вкладку |
| `Ctrl+Tab` / `Ctrl+Shift+Tab` | Следующая / предыдущая вкладка |
| `Ctrl+L` / `Alt+D` | Фокус на адресную строку |
| `Ctrl+R` / `F5` | Обновить страницу |
| `Ctrl+D` | Добавить в закладки |
| `Ctrl+H` | История |
| `Ctrl+J` | Загрузки |
| `Ctrl+Shift+K` | Менеджер Cookie |
| `Ctrl+Shift+F` | Режим фокуса |
| `Ctrl+,` | Настройки |
| `F1` | Шпаргалка по горячим клавишам |
| `Esc` | Закрыть меню / панель / выйти из фокуса |
| `Ctrl+F` | Поиск на странице |
| `Ctrl+Shift+N` | Новая вкладка в инкогнито |
| `Ctrl+Shift+A` | Поиск по вкладкам |
| `Ctrl+Shift+E` | Вертикальные вкладки |
| `Ctrl+Shift+R` | Режим чтения |
| `Ctrl+ + / − / 0` | Увеличить / уменьшить / сбросить масштаб |

Все сочетания, кроме системных, можно переназначить в Настройках → Прочее → Горячие клавиши.

### Установка

1. Установите **Microsoft Edge WebView2 Runtime** (есть в Windows 11 и в большинстве сборок Windows 10).
2. Положите `Lumina.exe` и `WebView2Loader.dll` в одну папку и запустите `Lumina.exe`.
3. По желанию: Настройки → Браузер → **Сделать Lumina браузером по умолчанию** и подтвердите выбор в Windows.

Данные пользователя (настройки, история, закладки, пароли, сессия, расширения) хранятся локально в `%LOCALAPPDATA%\Lumina`. Телеметрии и облачной синхронизации нет.

### Сборка из исходников

Требования: Windows 10/11 x64, Rust (edition 2024), MSVC Build Tools и Windows SDK.

```powershell
powershell -ExecutionPolicy Bypass -File build.ps1
```

или `cargo build --release --manifest-path glass_src/Cargo.toml`. Результат — `glass_src/target/release/Lumina.exe`.

---

© razelol1337 · Lumina
