# Fitur yang belum didukung

Dokumen ini mencatat batas versi `portui` saat ini. “Belum didukung” berarti
fiturnya tidak tersedia atau sengaja ditolak; jangan mengandalkan perilaku
implisit.

## Network dan platform

- Remote-host, SSH, cloud, subnet, dan internet port scanning.
- Unix domain socket inspection.
- Connection history, active network monitoring, packet capture, atau traffic
  analysis.
- Listener selain TCP/UDP.
- Automatic HTTP/HTTPS probe. Command `portui probe` belum tersedia.
- Redirect atau request ke URL remote.
- Kepastian akses publik. Bind ke `0.0.0.0`/`::` hanya berarti semua interface;
  firewall, NAT, dan security rule tidak diperiksa.
- Perubahan firewall, NAT, routing, atau reservasi port.
- Automatic port reassignment ketika konflik.
- Windows graceful process signaling yang setara dengan Unix `SIGTERM`.
- Jaminan PID/process metadata ketika OS atau permission tidak menyediakannya.

## Docker dan orchestration

- Remote Docker daemon. Hanya socket/named pipe lokal dan endpoint loopback yang
  divalidasi yang diterima.
- Kubernetes, Podman API, containerd, Nomad, dan orchestrator lain.
- Docker Compose file discovery atau modification.
- Automatic container restart.
- Docker container restart dan force kill sebagai action pengguna.
- Automatic stop untuk container yang berkonflik.
- Perubahan Docker network atau published-port configuration.
- Attribution container hanya berdasarkan nama. Tanpa metadata Docker atau
  mapping yang kuat, ownership tetap unknown/inferred.

## Process action

- Automatic process termination ketika port berkonflik.
- Default force kill. Force kill selalu membutuhkan flow eksplisit.
- Privilege escalation, relaunch melalui `sudo`, atau prompt password sudo.
- Menembus permission OS untuk memberi sinyal atau membaca metadata.
- Menjalankan ulang command milik proses yang sedang di-inspect.
- Restart proses.
- Process-tree management lengkap untuk memilih parent/child dari UI.
- Override protected-process melalui keypress TUI. Override hanya tersedia
  melalui flag CLI eksplisit.

## Project dan metadata

- Full-filesystem project scan atau repository indexing.
- Membaca file project secara arbitrer untuk menebak ownership.
- Environment-variable inspection.
- Process memory inspection.
- Secret recovery dari command yang sudah disensor.
- Project attribution berdasarkan nomor port saja.
- Jaminan bahwa inferensi HTTP, project, atau host-network container selalu
  benar. Confidence pada output harus diperhatikan.

## TUI dan user experience

- Membuka browser dari TUI.
- Editor config atau wizard `config init`; file TOML dibuat manual pada path dari
  `portui config path`.
- Editable settings screen di TUI.
- Mouse control.
- Multi-row destructive action; selection beberapa row belum menjadi batch
  stop/kill.
- Historical graph, metrics dashboard, system tray, GUI, dan web dashboard.
- Clipboard pada session yang tidak menyediakan clipboard backend, misalnya
  sebagian session SSH/headless.

## Integrasi dan operasional

- Telemetry, analytics, crash upload, atau remote logging.
- Remote API/server mode.
- Plugin system.
- Automatic update.
- Shell command execution melalui string. `portui run` hanya menjalankan
  executable dan argument yang diberikan secara terpisah.

## Bukan bug

Kondisi berikut adalah degradasi yang memang dirancang:

- Docker tidak aktif: row host tetap ditampilkan dengan warning.
- Process keluar ketika snapshot: row dapat hilang pada refresh berikutnya.
- Permission ditolak: port tetap ditampilkan jika tersedia, owner dapat menjadi
  `<restricted>`.
- Clipboard gagal: aplikasi tetap berjalan dan menampilkan pesan status.
- Status dual-stack tidak dapat dipastikan: conflict check mengembalikan
  `indeterminate`.
- URL tidak disarankan: service tidak memiliki sinyal HTTP yang cukup; gunakan
  copy address/port.

## Kapan fitur baru layak ditambahkan

Tambahkan fitur hanya jika attribution dan safety dapat dipertahankan. Fitur
yang mengubah state harus tetap meminta konfirmasi, memvalidasi ulang target,
tidak membentuk shell string, dan tidak menaikkan privilege diam-diam.
