Review-2 (read-only; tidak ada file diubah). Ringkasan: 9/16 temuan review-1 tuntas, 7 sebagian; 5 kontradiksi/regresi baru (B) dan 3 klaim belum sah (C). TD=docs/TECHNICAL_DECISIONS.md, AR=docs/ARCHITECTURE.md.

**(a) Status temuan review-1**
1. [Critical→rendah] Close=hide: jalur pulih nyata (TD:38; AR:12,21), tetapi AR:34 masih open dan tak ada indikator note tersembunyi saat app berjalan. Fix: indikator/entri Notes pada aktivasi; tutup AR:34.
2. [High→selesai] Timer 2 s: debounce 500 ms + deadline tidak reset, satu pemilik, generation (TD:26,29); tes 10 s+SIGKILL (TD:33).
3. [High→selesai] Power loss: NORMAL dibuang, FULL untuk semua commit (TD:25); status "belum diverifikasi" (TD:34).
4. [High→sedang] Kuarantina: 3 file + dump (TD:44). Sisa: `.dump` justru gagal pada DB korup, `.recover` tak dipakai, CLI sqlite3 tak dideklarasikan (TD:13). Fix: `.recover` via CLI terdeklarasi atau iterasi rusqlite; toleran -wal/-shm absen.
5. [High→rendah] Geometri/z: commit saat drag selesai (TD:27), z ditulis (TD:28). Sisa: timer 300 ms dapat commit saat jeda mid-drag (klaim "saat selesai" tidak akurat); restore z relatif/keep_above tak didefinisikan (AR:10). Fix: perbaiki klaim + aturan z saat restart.
6. [High→selesai] Otoritas flush: cancel timer + generation, quit dibatalkan bila flush gagal (TD:26,29-30,39; AR:28).
7. [High→selesai] Konflik durability: NORMAL dihapus; klaim power loss jujur (TD:25,34-35).
8. [Medium→sedang] !Send: TD:15 memakai Rc (⇒ !Send) tetapi menulis "Store is moved"; compile-fail hanya `!Sync` (TD:15,70) sehingga regresi ke `Arc<Connection>` lolos. Fix: assert `Store: !Send`, buang "moved", Rc tak perlu.
9. [Medium→rendah] Multi-instance: GApplication + busy_timeout (TD:16; AR:25) sesuai saran, tetapi "lock/enforced" salah label; tanpa D-Bus tak ada mutual exclusion. Fix: flock pada direktori DB sebagai primer.
10. [Medium→selesai] Undo: 256 KiB diff per note (TD:48) menjawab 200 snapshot; catatan budget di C3.
11. [Medium→selesai] Startup: quick_check tiap launch, full hanya unclean/7 hari (TD:43).
12. [Medium→rendah] X11: fokus note baru, clamp workarea, workspace/sticky (TD:55-57) terjawab; z-order restore tak ada dan xfwm4 masih MEASURE (TD:56). Fix: definisikan z, ukur.
13. [Medium→sedang] Tes: ENOSPC/EIO, Xvfb, dua instance (TD:69-71); hilang tes kuarantina sidecar dan !Send; "SIGKILL random" tetap flaky (TD:69). Fix: tes kuarantina + jadwal kill deterministik.
14. [Low→selesai] Config: tabel + default (TD:21).
15. [Low→selesai] Blink: diukur tanpa fokus (TD:52); sisa kontradiksi D10 ada di B2.
16. [Low→selesai] Trash 30 hari + Empty Trash, backup harian VACUUM INTO 7 (TD:39-40,45); penjadwalan ada di B2.

**(b) Kontradiksi/regresi baru**
B1 [rendah] TD:4 "tidak ada nilai terukur" vs TD:7 (GTK 3.24.49) dan TD:75-76 (RAM/disk) yang terukur tanpa tag.
B2 [sedang] TD:51 "timer hanya saat note dirty" vs TD:27 (settle 300 ms), TD:45 (backup harian), TD:52 (blink); tak ada scheduler backup/purge saat app hidup berhari-hari, dan VACUUM INTO di main thread (TD:51) dapat membekukan UI.
B3 [sedang] TD:15 Rc ⇒ Store !Send vs "Store is moved"; tes !Sync tidak menguji klaim (lihat 8).
B4 [sedang] AR:6, TD:29: flush SQLite pada SIGTERM/SIGINT tanpa mekanisme signal-safe; handler POSIX tidak boleh memanggil SQLite. Fix: g_unix_signal_add/self-pipe ke main loop.
B5 [sedang] AR:25/TD:16 "single instance enforced" hanya per sesi D-Bus; dua sesi user sama (fast user switching) atau beda user dengan path DB sama tetap bisa membuka DB—path/permission DB tak didefinisikan. Fix: flock + direktori DB 0700 per user.

**(c) Klaim salah/belum terukur dinyatakan fakta**
C1 [rendah] TD:15,33,70-71 memakai bentuk sekarang ("asserts/covered by a test") padahal repo hanya berisi docs—belum ada kode/tes. Nyatakan "planned".
C2 [sedang] TD:33 "loss ≤2 s" adalah wall-clock yang berasumsi main loop tidak diblokir; TD:45+TD:51 (VACUUM tanpa worker) dapat melanggarnya.
C3 [rendah] TD:43 menyebut quick_check "(cheap)" dan TD:74 "startup <1 s" tanpa pengukuran; quick_check tetap O(N).

Kesimpulan: revisi 2 memperbaiki inti Critical/High, tetapi `.dump` pada DB korup, tes !Send, z-order, signal-safe flush, dan klaim single-instance masih harus diperbaiki sebelum Phase 2.
