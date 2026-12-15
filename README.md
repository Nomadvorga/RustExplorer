# RustExplorer

Файловый менеджер для Windows 11 на Rust. Интерфейс использует Win32, DirectWrite и Direct2D. За представление файлов и часть операций отвечает Windows Shell.

[Скачать последнюю сборку для Windows x64](https://github.com/Nomadvorga/RustExplorer/releases/latest/download/RustExplorer.exe) · [История изменений](CHANGELOG.md) · [Замеры анимаций](docs/motion.md)

## Возможности

- Вкладки, история переходов, восстановление закрытой вкладки и поиск по папке.
- Адресная строка с меню подпапок, закреплённые места, диски и быстрый доступ.
- Фильтры столбцов, сортировка, группировка, изменение масштаба через Ctrl и колесо мыши, области просмотра и сведений.
- Контекстные меню, интеграция с установленными приложениями и создание архивов ZIP, 7z и TAR с помощью системного `tar.exe`.

## Запуск и сборка

Запустите `RustExplorer.exe` или передайте путь к папке первым аргументом. Для сборки нужны Rust stable с инструментарием MSVC, Visual Studio Build Tools с компонентами C++ и Windows SDK.

```powershell
cargo build --locked --release
.\target\release\RustExplorer.exe "$HOME\Downloads"
```

## Измерение запуска

```powershell
.\benchmark.ps1 .\target\release\RustExplorer.exe -Rounds 6 -Items 500
```

Скрипт поочерёдно запускает Проводник и RustExplorer в новых папках. В каждой паре обе программы получают одну папку. Порядок меняется от пары к паре. Измеряется время от запуска процесса до обнаружения двух видимых имён файлов через UI Automation. На результат влияют кеши Windows и задержка UI Automation.
