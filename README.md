# portui

`portui` adalah aplikasi terminal untuk menjawab pertanyaan sederhana:

> Port 3000 sedang dipakai oleh apa?

Satu tampilan menggabungkan listening port lokal, proses host, published port
Docker, service Docker Compose, pemilik project, konflik port, dan tindakan stop
yang aman.

```text
┌ Ports ──────────────────────────────────────────────────────────────────────┐
│ PORT  PROTO  ADDRESS      PROCESS       PID    SOURCE  PROJECT    STATE     │
│ 3000  TCP    localhost    next-server   18232  host    tuenel     LISTEN    │
│ 5432  TCP    all IPv4     postgres      8291   docker  collamn    LISTEN    │
│ 6379  TCP    localhost    redis-server  9102   docker  zapvision  LISTEN    │
├─────────────────────────────────────────────────────────────────────────────┤
│ next-server · PID 18232 · tuenel/apps/web                                  │
│ http://localhost:3000 · inferred                                           │
└─────────────────────────────────────────────────────────────────────────────┘
```

> **portui is read-only by default. It never kills a process or stops a container without an explicit user action and confirmation.**

## Fitur utama

- Melihat listener TCP dan, jika diminta, UDP.
- Menampilkan alamat bind, PID, nama proses, command yang sudah disensor, dan
  working directory.
- Menggabungkan port host dengan published port Docker tanpa menganggap semua
  proses sebagai container.
- Membaca project dan service dari label Docker Compose.
- Menghubungkan proses ke project terdaftar atau Git root terdekat.
- Memeriksa konflik port sebelum menjalankan command lain.
- Mengirim graceful termination, force kill, atau Docker stop dengan konfirmasi.
- Menghasilkan output tabel atau JSON berversi.
- Tetap menampilkan port ketika metadata proses dibatasi oleh permission OS.

## 1. Persiapan

Untuk membangun dari source, siapkan:

- Git.
- Rust stable dengan `rustc` minimal versi 1.85.
- Terminal interaktif.
- Docker hanya jika ingin melihat atau menghentikan container. Docker bukan
  syarat untuk memakai fitur host.

Periksa instalasi:

```bash
git --version
rustc --version
cargo --version
```

Jika Rust belum terpasang, instal melalui
[`rustup`](https://www.rust-lang.org/tools/install), lalu buka ulang terminal.

`portui` tidak membutuhkan `lsof`, `ss`, `netstat`, `ps`, atau Docker CLI untuk
operasi utamanya. Program membaca API sistem operasi dan Docker Engine secara
langsung.

## 2. Ambil source code

```bash
git clone https://github.com/alan/whosonport.git
cd whosonport
```

Kalau source sudah ada di komputer, cukup masuk ke root workspace—direktori yang
berisi `Cargo.toml`.

## 3. Build dan instal

Build debug untuk development:

```bash
cargo build
```

Build binary release:

```bash
cargo build --release
```

Binary hasil build berada di:

```text
target/release/portui
```

Di Windows:

```text
target\release\portui.exe
```

Jalankan langsung dari workspace:

```bash
./target/release/portui --help
```

Atau instal ke Cargo bin directory:

```bash
cargo install --path apps/cli --locked
portui --version
```

Jika shell menampilkan `portui: command not found`, tambahkan Cargo bin directory
ke `PATH`. Lokasi default Unix adalah `$HOME/.cargo/bin`; di Windows biasanya
`%USERPROFILE%\.cargo\bin`.

## 4. Pemakaian pertama

Jalankan tanpa subcommand untuk membuka TUI:

```bash
portui
```

Atau mulai dari mode CLI:

```bash
portui list
```

Contoh investigasi port 3000 dari awal:

```bash
# 1. Cari semua listener
portui list

# 2. Periksa apakah 3000 sedang dipakai
portui check 3000

# 3. Lihat detail pemiliknya
portui inspect 3000
```

Output detail dapat memuat process, PID, project, command yang sudah disensor,
directory, alamat bind, dan saran URL jika service kemungkinan HTTP.

## 5. Memakai TUI

Tabel utama diperbarui setiap 2000 ms secara default. Selection dipertahankan
ketika data berubah dan hanya satu refresh berjalan pada satu waktu.

| Tombol | Aksi |
|---|---|
| `q` | Keluar |
| `ctrl-c` | Tutup modal/search, atau keluar |
| `j` / `↓`, `k` / `↑` | Pindah baris |
| `g`, `G` | Ke baris pertama/terakhir |
| `tab`, `shift-tab` | Pindah fokus tabel/detail |
| `enter` | Inspect baris terpilih |
| `/` | Search |
| `esc` | Tutup modal atau bersihkan search |
| `f` | Buka filter |
| `z` | Ganti urutan sort |
| `1`, `2`, `3`, `4` | Semua/host/Docker/konflik |
| `space` | Tandai baris |
| `c` | Copy address atau URL yang diinferensikan |
| `p` | Copy nomor port |
| `r` | Refresh sekarang |
| `t` | Buka konfirmasi graceful termination |
| `K` | Buka force-kill; PID harus diketik ulang |
| `s` | Buka konfirmasi Docker stop |
| `P`, `U` | Filter berdasarkan project/user baris terpilih |
| `?` | Help |

Di dalam modal filter:

| Tombol | Filter |
|---|---|
| `t`, `u` | TCP/UDP |
| `l`, `e` | Loopback/listener non-loopback |
| `4`, `6` | IPv4/IPv6 |
| `?`, `h` | Owner tidak diketahui/HTTP-like |
| `x` | Reset semua filter |
| `enter` | Tutup filter |

Search mencocokkan port, alamat, PID, process, project, container, image, dan
command yang ditampilkan.

Ubah interval refresh hanya untuk sesi saat ini:

```bash
portui --refresh 1000
portui --no-auto-refresh
```

Nilai auto-refresh yang diterima adalah 500–60000 ms.

## 6. Perintah CLI

```text
portui
portui list
portui inspect <port>
portui inspect --pid <pid>
portui inspect --container <name-or-id>
portui check <port-or-binding>
portui run --port <port> -- <command>
portui stop --pid <pid>
portui kill --pid <pid> --force
portui docker stop <container>
portui projects
portui config path
portui config show
portui config validate
portui doctor
portui completions <shell>
```

Help untuk setiap command selalu menjadi referensi opsi terbaru:

```bash
portui --help
portui list --help
portui docker stop --help
```

### List dan filter

```bash
portui list
portui list --udp
portui list --source host
portui list --source docker
portui list --project collamn
portui list --all-containers
portui list --format json
```

TCP ditampilkan secara default. Gunakan `--udp` untuk menyertakan UDP.

### Inspect

```bash
portui inspect 3000
portui inspect --pid 18232
portui inspect --container collamn-postgres
portui inspect 3000 --format json
```

### Check konflik port

```bash
portui check 3000
portui check 127.0.0.1:3000
portui check '[::1]:3000'
portui check 5353 --protocol udp
portui check 3000 --format json
```

Exit code `check`:

| Kode | Arti |
|---:|---|
| `0` | Port tersedia |
| `1` | Port sedang dipakai |
| `2` | Binding/argument tidak valid |
| `3` | Kemampuan sistem tidak cukup untuk memastikan |
| `4` | Error internal dari entry point |

Conflict check memahami protocol dan alamat bind. Contohnya,
`0.0.0.0:3000` berkonflik dengan `127.0.0.1:3000`, tetapi TCP dan UDP dinilai
terpisah. Kondisi dual-stack IPv4/IPv6 yang tidak dapat dipastikan akan
dilaporkan sebagai `indeterminate`, bukan ditebak.

### Jalankan command hanya jika port kosong

```bash
portui run --port 3000 -- pnpm dev
portui run --port 3000 --port 5432 -- pnpm dev
portui run --bind 127.0.0.1:8071 -- cargo run
```

Urutannya:

1. `portui` mengambil snapshot baru.
2. Semua binding diperiksa.
3. Jika semuanya kosong, executable dijalankan dengan argument terpisah.
4. Jika ada yang terpakai atau statusnya tidak pasti, command tidak dijalankan.

Tidak ada shell string yang dibentuk dan proses konflik tidak pernah dihentikan
otomatis.

### Stop proses dengan aman

Graceful termination:

```bash
portui stop --pid 18232
```

Force kill harus menyertakan `--force`:

```bash
portui kill --pid 18232 --force
```

Di terminal interaktif, program menjelaskan aksi lalu meminta konfirmasi. Dalam
script atau input noninteraktif, tambahkan `--yes`:

```bash
portui stop --pid 18232 --yes
portui kill --pid 18232 --force --yes
```

Sebelum memberi sinyal, `portui` memeriksa ulang PID, start time, dan identitas
proses untuk mengurangi risiko PID reuse. PID 1, proses `portui` sendiri,
ancestor terminal/shell, serta proses sistem/session kritis ditolak secara
default. `--allow-protected` adalah override CLI eksplisit untuk operator yang
benar-benar memahami risikonya.

Di Windows, graceful signal bergaya Unix tidak selalu tersedia dan akan
dilaporkan apa adanya. Force termination tetap merupakan aksi terpisah.

### Stop container Docker

```bash
portui docker stop collamn-postgres
portui docker stop collamn-postgres --yes
```

Container ID dan running state diperiksa ulang sebelum Docker stop dikirim.
Timeout default adalah 10 detik dan dapat diubah melalui config.

### Doctor dan shell completion

Periksa capability serta warning:

```bash
portui doctor
```

Generate completion:

```bash
portui completions bash > portui.bash
portui completions zsh > _portui
portui completions fish > portui.fish
portui completions powershell > _portui.ps1
```

Perintah tersebut hanya menghasilkan teks completion ke standard output.
Pemasangannya mengikuti mekanisme shell masing-masing.

## 7. Docker dan Docker Compose

Docker bersifat opsional. Jika daemon tidak tersedia, listener host tetap
ditampilkan dan warning Docker muncul tanpa menggagalkan snapshot.

`portui` memakai Docker Engine API dan membedakan host-side dengan
container-side port:

```text
127.0.0.1:15432 on host -> 5432/tcp in container
```

Project dan service Compose dibaca dari label resmi seperti:

```text
com.docker.compose.project
com.docker.compose.service
com.docker.compose.project.working_dir
com.docker.compose.project.config_files
```

Nama container saja tidak dianggap bukti ownership. Proses `docker-proxy` juga
direkonsiliasi dengan metadata Docker agar row tidak diduplikasi.

Endpoint yang diterima hanya socket Unix lokal, named pipe Docker Desktop di
Windows, dan endpoint loopback yang dikonfigurasi eksplisit. Remote Docker host
ditolak dengan sengaja.

## 8. Project ownership

Urutan attribution project:

1. Label project Docker Compose.
2. Working directory Docker Compose.
3. Registered project root yang mencakup working directory proses.
4. Git root dalam parent directory yang dibatasi.
5. Registered root yang mencakup executable.
6. Hint development command atau nama yang lemah.

Project terdaftar yang paling dalam dipilih untuk nested project/monorepo.
Informasi yang hanya berupa perkiraan ditandai dengan confidence yang sesuai.

> **portui does not scan the entire filesystem to identify projects. It resolves projects only from process paths, Docker metadata, registered roots, and bounded parent-directory inspection.**

## 9. Konfigurasi

Program tetap dapat berjalan tanpa file config dan memakai default yang aman.
Cari lokasi config untuk sistem operasi aktif:

```bash
portui config path
```

Buat directory dan file `config.toml` pada path yang ditampilkan. Contoh:

```toml
version = 1

[refresh]
interval_ms = 2000
pause_when_unfocused = false

[display]
show_udp = false
show_loopback = true
show_ipv6 = true
resolve_project_names = true
compact_addresses = true

[actions]
default_process_signal = "term"
confirmation_required = true
allow_force_kill = true
allow_container_stop = true
container_stop_timeout_seconds = 10

[docker]
enabled = true
socket = "auto"

[project_detection]
max_parent_depth = 8

[[projects]]
name = "tuenel"
path = "/home/user/projects/tuenel"
scheme = "http"
```

Path project harus absolut dan directory-nya harus sudah ada. Setelah mengubah
config:

```bash
portui config validate
portui config show
```

Validasi mencakup versi schema, interval refresh, timeout stop, signal, format
socket Docker, project duplikat, root duplikat, dan keberadaan directory project.

## 10. URL dan clipboard

`portui` tidak menganggap semua TCP port sebagai HTTP. Saran URL hanya dibuat
dari sinyal seperti process/command web development, scheme project terdaftar,
atau port HTTPS yang umum. Karena ini inferensi, TUI menampilkan label
`inferred`.

Tekan `c` untuk menyalin URL jika tersedia; jika tidak, alamat lokal yang
disalin. Tekan `p` untuk menyalin nomor port. Kegagalan clipboard hanya menjadi
pesan status dan tidak menghentikan aplikasi.

Tidak ada request jaringan otomatis untuk menguji setiap port.

## 11. JSON untuk script

`list`, `inspect`, dan `check` mendukung `--format json`:

```bash
portui list --format json
portui inspect 3000 --format json
portui check 3000 --format json
```

Dokumen JSON memiliki `schema_version: 1`, waktu snapshot UTC, capability,
warning, confidence attribution, dan status redaction command. Secret seperti
password, token, API key, credential, serta control character terminal tidak
ditampilkan mentah.

## 12. Permission dan exposure

Root tidak diperlukan. Jika OS membatasi metadata:

```text
80  <restricted>  -
```

Port tetap ditampilkan jika bisa, disertai capability warning. `portui` tidak
menjalankan ulang dirinya dengan `sudo`, tidak meminta password sudo, dan tidak
menaikkan privilege diam-diam.

Alamat `0.0.0.0` berarti listener menerima koneksi pada semua interface IPv4;
`::` berarti semua interface IPv6. Itu bukan bukti bahwa service dapat diakses
dari internet—firewall, NAT, jaringan container, dan security rule masih dapat
membatasi akses.

Lihat [panduan permission](docs/permissions.md) dan
[dukungan platform](docs/platform-support.md).

## 13. Troubleshooting

### Docker unavailable

Pastikan Docker daemon/Desktop sedang berjalan dan user mempunyai akses ke
socket lokal. Jika tidak membutuhkan Docker, nonaktifkan:

```toml
[docker]
enabled = false
socket = "auto"
```

### PID atau command tampil restricted

Ini biasanya batas permission OS atau proses sudah keluar saat snapshot.
Jalankan sebagai user pemilik proses bila memang sesuai kebijakan sistem.
Jangan memakai root hanya untuk memulai `portui`.

### Port hilang ketika di-inspect

Socket dan proses dapat berhenti di antara dua snapshot. Kondisi ini normal;
jalankan `portui list` atau tekan `r` lagi.

### Clipboard unavailable

Clipboard bisa tidak tersedia pada session SSH/headless atau desktop yang tidak
menyediakan clipboard backend. Nomor port dan alamat tetap terlihat untuk
disalin manual.

### UDP tidak terlihat

UDP dimatikan secara default:

```bash
portui list --udp
```

Untuk TUI, set `display.show_udp = true` di config.

## 14. Platform support

| Capability | Linux | macOS | Windows |
|---|---:|---:|---:|
| TCP/UDP listener | Ya | Ya | Ya |
| PID attribution | Tergantung permission | Tergantung permission | Tergantung permission |
| Graceful host signal | SIGTERM | SIGTERM | Dilaporkan unavailable jika tidak didukung |
| Force termination eksplisit | Ya | Ya | Ya |
| Docker lokal | Unix socket | Docker Desktop/Unix socket | Named pipe |

Linux memakai structured `/proc` socket tables dan FD symlink. macOS dan
Windows memakai API socket platform melalui `netstat2`. Detail capability
selalu tersedia melalui `portui doctor`.

## 15. Yang belum didukung

Daftar yang lebih lengkap dan alasannya ada di
[`docs/unsupported.md`](docs/unsupported.md). Ringkasnya, versi ini belum
mendukung Kubernetes, remote/SSH/cloud scanning, HTTP probing, firewall changes,
automatic port reassignment, process/container restart otomatis, connection
history, packet capture, telemetry, atau web dashboard.

## 16. Development

Jalankan quality gate dari root workspace:

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace --all-features
cargo deny check
cargo build --workspace --release
```

Struktur dan keputusan teknis dijelaskan di:

- [Architecture](docs/architecture.md)
- [Process attribution](docs/process-attribution.md)
- [Safety](docs/safety.md)
- [Platform support](docs/platform-support.md)
- [Unsupported features](docs/unsupported.md)

## 17. Security

Command line proses disensor sebelum ditampilkan dan tidak dicatat utuh dalam
log. Metadata proses tidak pernah dieksekusi. `portui` tidak membaca environment
variable atau memory proses, tidak menghubungi host remote, tidak mengubah
firewall, dan tidak memiliki telemetry.

Jangan membuka public issue untuk vulnerability yang dapat membocorkan secret
proses atau memberi sinyal ke target yang salah. Gunakan private security
advisory repository. Sertakan platform, versi `portui`, langkah reproduksi, dan
dampak tanpa credential asli.
