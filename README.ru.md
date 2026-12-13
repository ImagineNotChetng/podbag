# podbag

<img src="desktop/icons/128x128.png" alt="podbag" width="120" align="right">

Контейнерный движок без демона в одном статическом бинарном файле.
Он хранит образы по файлам: файл, общий для многих образов, хранится один раз.
Используйте командную строку или [Podbag Desktop](#podbag-desktop).

[![CI](https://github.com/SteelCrab/podbag/actions/workflows/ci.yml/badge.svg)](https://github.com/SteelCrab/podbag/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/SteelCrab/podbag)](https://github.com/SteelCrab/podbag/releases/latest)
[![crates.io](https://img.shields.io/crates/v/podbag)](https://crates.io/crates/podbag)
[![License](https://img.shields.io/badge/license-Apache--2.0-blue)](LICENSE)
[![Website](https://img.shields.io/badge/website-podbag.dev-2a78d6)](https://podbag.dev)

[English](README.md) · [한국어](README.ko.md) · [日本語](README.ja.md) · [简体中文](README.zh-CN.md) · [Filipino](README.fil.md) · [Español](README.es.md) · [Tiếng Việt](README.vi.md) · **Русский**

<a href="https://podbag.dev/ru/#intro"><img src="docs/images/petclinic-intro-ru.jpg" alt="Смотреть видео о Podbag. Два релиза используют один JAR-файл." width="800"></a>

[Смотреть видео (1:42)](https://podbag.dev/ru/#intro) · [Открыть MP4 на GitHub](docs/media/petclinic-intro-ru.mp4)

## Содержание

- [Возможности](#возможности)
- [Podbag Desktop](#podbag-desktop)
- [Установка](#установка)
- [Использование](#использование)
- [Бенчмарки](#бенчмарки)
- [Сравнение с другими инструментами](#сравнение-с-другими-инструментами)
- [Документация](#документация)
- [Участие в разработке](#участие-в-разработке)
- [Лицензия](#лицензия)

## Возможности

- **Общие файлы для разных образов.** Одинаковые файлы в разных слоях могут совместно использовать место на диске и кеш страниц Linux.
- **Движок Linux, который работает по запросу.** Один процесс следит за контейнерами пользователя. Он завершается, когда останавливается последний контейнер и истекает время простоя.
- **Автоматическое выключение VM на macOS.** По умолчанию VM с Linux выключается после 60 секунд простоя. Следующая команда для контейнера снова запускает её.
- **Среда выполнения узла Kubernetes (`v0.2.0`).** В Linux команда `podbag cri serve` позволяет kubelet запускать поды напрямую через Podbag.
- **Перенос между движками (`v0.2.0`).** Копируйте образы, тома и остановленные контейнеры между движками, совместимыми с Docker. Источник остаётся на месте.

<picture><source media="(max-width: 600px) and (prefers-color-scheme: dark)" srcset="docs/images/storage-ru-tall-dark.svg"><source media="(max-width: 600px)" srcset="docs/images/storage-ru-tall-light.svg"><source media="(prefers-color-scheme: dark)" srcset="docs/images/storage-ru-dark.svg"><img alt="Анимация. У двух образов большая часть файлов общая. При хранении слоями слой хранится один раз, только если он одинаковый; верхний слой образа B отличается одним файлом, поэтому spring.jar и jackson.jar хранятся ещё раз: 8 файлов. podbag хранит каждый файл один раз: 6 файлов. Измерено на 8 сервисах Spring в 2 релизах: 2 970 MiB на диске со слоями (Docker), 903 MiB с podbag." src="docs/images/storage-ru-light.svg"></picture>

## Podbag Desktop

Управляйте контейнерами, образами, томами и сетями в Linux и macOS. Поддержка Windows экспериментальная и требует WSL 2. Запускайте, останавливайте и перезапускайте контейнер из списка. Откройте контейнер, чтобы следить за его журналами.

![Podbag Desktop: три запущенных и два остановленных примера контейнеров, их образы и опубликованные порты](docs/images/desktop-containers-en.png)

[Установите Podbag Desktop](#установка) или [соберите его из исходного кода](docs/usage.md#build-the-desktop-app) (на английском).

## Установка

### Podbag Desktop (рекомендуется)

Скачайте пакет для вашей системы из [последнего релиза](https://github.com/SteelCrab/podbag/releases/latest).

- **Linux (x86_64, arm64).** Установите `.deb` в Debian или Ubuntu либо `.rpm` в Fedora. Пакет включает движок.
- **macOS (Apple Silicon).** Откройте `podbag-desktop-aarch64-macos.dmg`. Перетащите `podbag` в папку «Программы», затем откройте его оттуда. При первом запуске разрешите его один раз: [Первый запуск на macOS](#первый-запуск-на-macos).
- **Windows (x86_64, ARM64, экспериментально).** Запустите `.msi` для вашего процессора. Если в релизе нет MSI, скачайте его из успешного [запуска CI](https://github.com/SteelCrab/podbag/actions/workflows/ci.yml?query=branch%3Amain). Включите WSL 2, чтобы запускать контейнеры.

Приложение включает CLI. Если в терминале нет `podbag`, приложение предлагает установить команду `podbag`. Команда использует CLI приложения, поэтому обновляется вместе с приложением.

### Первый запуск на macOS

podbag не прошёл нотаризацию в Apple. Поэтому macOS блокирует приложение или CLI, скачанные браузером, пока вы не разрешите их один раз.

1. Откройте `podbag` из папки «Программы». macOS сообщает, что не может проверить podbag на вредоносное ПО. Нажмите **Готово**.
2. Откройте **Системные настройки > Конфиденциальность и безопасность**. Рядом с сообщением о `podbag` нажмите **Все равно открыть** и подтвердите паролем.

Чтобы пропустить эти шаги, установите podbag из терминала. Файлы, скачанные через `curl`, не блокируются.

```sh
curl -fsSL https://podbag.dev/install.sh | PODBAG_DESKTOP=1 sh   # Podbag Desktop
curl -fsSL https://podbag.dev/install.sh | sh                    # the CLI only
```

### CLI для Linux (x86_64, arm64) и macOS (Apple Silicon)

```sh
curl -fsSL https://podbag.dev/install.sh | sh
podbag --version
```

Установщик проверяет контрольную сумму SHA-256 релиза и устанавливает CLI в `/usr/local/bin`. Чтобы обновить CLI, запустите установщик снова.

Для Linux нужны ядро 5.12 или новее и cgroup v2. Запустите `podbag check`, чтобы увидеть, каких требований не хватает. Для мостовой сети без root проверьте пакеты `uidmap` и `passt`. [Требования для Linux](docs/usage.md#requirements-on-linux) (на английском)

Для ручной установки скачайте бинарный файл для вашей ОС и процессора и проверьте его по `SHA256SUMS`. Сделайте его исполняемым с помощью `chmod +x`. На Mac также выполните для него `xattr -d com.apple.quarantine`. [Загрузки релиза](https://github.com/SteelCrab/podbag/releases/latest)

### CLI для Windows (экспериментально)

Включите WSL 2 командой `wsl --install` в окне PowerShell от имени администратора и перезапустите Windows. Скачайте `podbag-x86_64-windows.exe` или `podbag-aarch64-windows.exe` для вашего процессора. Сравните его хеш SHA-256 с `SHA256SUMS`, затем переименуйте файл в `podbag.exe`. [Загрузки релиза](https://github.com/SteelCrab/podbag/releases/latest)

```powershell
.\podbag.exe run --rm alpine echo hello
```

### Другие способы установки

- **Cargo в Linux.** Выполните `cargo install --locked podbag`, чтобы установить опубликованный CLI.
- **Сборка из исходного кода.** Соберите CLI и Podbag Desktop с помощью Rust. [Руководство по сборке](docs/build.md) (на английском)

## Использование

### Запуск контейнера

Эта команда выводит `hello` и удаляет контейнер, когда он завершается.

```sh
podbag run --rm alpine echo hello
```

Запустите nginx на порту 8080, отправьте запрос и проверьте журнал доступа.

```sh
podbag run -d --name web -p 8080:80 nginx:alpine
podbag ps
curl -I http://localhost:8080/
podbag logs web
podbag exec web nginx -v
podbag stop web && podbag rm web
```

### Docker CLI и Compose

Linux с пользователем без root и заданной переменной `XDG_RUNTIME_DIR`

```sh
podbag system service &
podbag_socket="unix://$XDG_RUNTIME_DIR/podbag/docker.sock"
```

macOS

```sh
podbag vm start
podbag_socket="unix://$HOME/.podbag/run/docker.sock"
```

Когда сокет задан, выполните эти команды в проекте, где `compose.yaml` использует опубликованные образы.

```sh
docker --host "$podbag_socket" ps
docker --host "$podbag_socket" compose up -d
docker --host "$podbag_socket" compose down
```

### Копирование образа из Docker (`v0.2.0`)

Запустите оба движка. Если в Docker есть локальный образ `alpine:latest`, скопируйте его в Podbag с помощью Podbag CLI v0.2.0 или новее.

```sh
podbag migrate --from docker --to podbag image alpine:latest
```

[Руководство по переносу](docs/usage.md#migrate-between-engines-or-kubernetes-clusters) (на английском) · [Справочник команд](docs/usage.md) (на английском)

## Бенчмарки

<img src="docs/images/perf-ru.svg" alt="Сравнение podbag с Docker, Podman и Kiri на одной Linux VM: контейнер запускается за 5,9 ms (Docker 73,7 ms); 100 контейнеров занимают 109 MiB (Docker 576 MiB); без контейнеров ничего не работает (Docker 202 MiB); 8 сервисов Spring в 2 релизах занимают 903 MiB диска (Docker 2 970 MiB) и 342 MiB кеша страниц (Docker 983 MiB). С кластером kind процессы движка занимают 7,2 MiB (Docker 200 MiB). Как среда выполнения узла Kubernetes при 30 подах его процессы занимают 6,7 MiB (containerd 277 MiB)." width="800">

<sub>То же сравнение в виде видео: [perf-ru.mp4](docs/media/perf-ru.mp4).</sub>

<img src="docs/images/kind-ru.svg" alt="kind на podbag: с кластером kind из одного узла процессы движка занимают 7,2 MiB (Docker 200 MiB); при запуске кеш страниц занимает 1 402 MiB (Docker 1 841 MiB); хранилище занимает 1 907 MiB (Docker 2 240 MiB)." width="800">

<sub>Бенчмарк kind в виде видео: [kind-ru.mp4](docs/media/kind-ru.mp4).</sub>

<table>
<tr>
<td><picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/start-dark.svg"><img alt="Запуск контейнера, медиана, ms: podbag root 5,9; Kiri 9,8; Podman 56,9; Docker 73,7" src="docs/images/start-light.svg"></picture></td>
<td><picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/memory-dark.svg"><img alt="Память для 100 контейнеров, MiB: podbag root 109; Kiri 120; Podman 217; Docker 576" src="docs/images/memory-light.svg"></picture></td>
</tr>
<tr>
<td><picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/disk-dark.svg"><img alt="Диск для 8 сервисов Spring в 2 релизах, MiB: podbag root 903; Podman 1783; Kiri 2960; Docker 2970" src="docs/images/disk-light.svg"></picture></td>
<td><picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/cache-dark.svg"><img alt="Кеш страниц 16 сервисов Spring, MiB: podbag root 342; Kiri 964; Podman 971; Docker 983" src="docs/images/cache-light.svg"></picture></td>
</tr>
</table>

- Медианы на одной VM с Linux: 4 CPU, 3,8 GiB, arm64.
- Версии: podbag 0.4.1, Podman 5.7.0, Docker 29.1.3, Kiri 0.2.1.
- Все результаты и способ измерения: [docs/benchmarks.md](docs/benchmarks.md) и
  [docs/benchmarks-msa.md](docs/benchmarks-msa.md) (на английском).
- В роли среды выполнения узла Kubernetes под k3s, с 30 подами: 2 процесса и 6,7 MiB против
  63 процессов (277 MiB) у containerd и 32 (85 MiB) у CRI-O: [docs/benchmarks-k8s.md](docs/benchmarks-k8s.md) (на английском).
- С локальным кластером kind из одного узла: процессы podbag занимают 7,2 MiB против
  8,4 MiB у Kiri, 18,0 MiB у Podman и 199,7 MiB у Docker: [docs/benchmarks-kind.md](docs/benchmarks-kind.md) (на английском).

## Сравнение с другими инструментами

| | podbag | Docker | OrbStack | Colima | Kiri |
|---|---|---|---|---|---|
| Где работает | Linux, macOS (Apple Silicon), Windows¹ | Linux; macOS и Windows с Docker Desktop | macOS | macOS, Linux | Linux, macOS, Windows |
| Что работает в фоне | ничего после завершения последнего контейнера (Mac: процесс ожидания на 2 MiB) | `dockerd`, `containerd`, shim для каждого контейнера | VM с Linux и Docker Engine | VM Lima с Docker или containerd | демон; в macOS и Windows — небольшая VM |
| Хранение образов | файлы, каждый хранится один раз | слои | слои | слои | слои, распаковываются при первом использовании |
| Mac: запуск `docker run`, медиана² | 14,4 ms | 97,4 ms | 90,4 ms | 73,6 ms | 11,8 ms |
| Mac: память через 6 минут после последнего контейнера² | 1,7 MiB | 950 MiB | 795 MiB | 1,54 GiB | 12 MiB |
| Лицензия | Apache-2.0 | Apache-2.0; Docker Desktop платный для крупных компаний | проприетарная | MIT | Apache-2.0 |

¹ Экспериментально. ² Измерено на одном Mac, для Docker — с Docker Desktop:
[docs/benchmarks.md](docs/benchmarks.md) (на английском).

<picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/architecture-dark.svg"><img alt="Docker Engine: docker CLI обращается к dockerd, dockerd обращается к containerd, а containerd запускает shim для каждого контейнера; образы — это слои. podbag: команда сама создаёт каждый контейнер, один keeper на пользователя следит за контейнерами, пока они работают; образы — это файлы, каждый хранится один раз." src="docs/images/architecture-light.svg"></picture>

- Как устроены части и в чём podbag пока отстаёт: [docs/architecture.md](docs/architecture.md) (на английском).

## Документация

- [Использование](docs/usage.md) (на английском): команды, тома, сети, ограничения, Docker API, TUI и GUI, macOS, Windows.
- [Архитектура](docs/architecture.md) (на английском): чем podbag отличается от Docker.
- [Сборка из исходного кода](docs/build.md) (на английском): Linux, macOS, Windows.
- [Бенчмарки](docs/benchmarks.md) и [бенчмарк микросервисов Spring](docs/benchmarks-msa.md) (на английском).

## Участие в разработке

- Мы рады issues и pull requests.
- См. [CONTRIBUTING.md](CONTRIBUTING.md) (на английском).

## Лицензия

[Apache License 2.0](LICENSE)
