# Catatan perubahan

Semua perubahan penting Muse Workspace dicatat di sini. Susunannya mengikuti [Keep a Changelog](https://keepachangelog.com/id-ID/1.1.0/), dan nomor versinya mengikuti [Semantic Versioning](https://semver.org/lang/id/).

## [Belum dirilis]

- **Peringatan kuota/sesi dan periksa semua akun.** Di **Pengaturan → Notifikasi**, atur ambang persen kuota (0 = mati) dan beri tahu bila sesi login akun berakhir; dipakai laptop lewat notifikasi Windows, sekali per kondisi. Tombol **Periksa semua akun** memeriksa sesi (dan exit VPN bila berlaku) untuk semua akun sekaligus dan menampilkan hasilnya di Pengaturan.
- **VPN per akun kini mendukung tautan VMess/VLESS.** Pilih **Tautan VMess/VLESS** di **Pengaturan → Atur VPN** atau **⋯ → Atur VPN**, tempel satu tautan `vmess://` atau `vless://`, dan aplikasi menerjemahkannya lewat Xray 26.11.9 (diunduh sekali saat disimpan, checksum SHA-256 diperiksa) menjadi SOCKS5 lokal untuk jendela Muse akun itu. Tautan tersimpan tersegel dengan akun Windows dan tidak pernah dikirim ke web; UUID-nya tidak tertulis di berkas konfigurasi sementara.

## [0.6.0] - 2026-12-21

- Daftar akun menampilkan jumlah balasan yang belum dibaca dan menyediakan filter **Belum dibaca**. Balasan baru yang terdeteksi pada sesi terbuka ditandai meskipun notifikasi dimatikan.
- Panel anggota grup menampilkan giliran, proses menjawab, persetujuan, dan balasan baru. Klik **Balasan baru** untuk membaca jawaban anggota.
- Notifikasi Windows membuka akun atau grup yang terkait.
- Gunakan **Perbarui katalog** untuk memuat produk Premium terbaru tanpa memasang versi aplikasi baru.

## Android 0.1.0-beta09 - 2026-12-21

- Status **Perlu persetujuan** dan tombol **Buka Muse** langsung diperbarui saat anggota grup memerlukan izin.

## Android 0.1.0-beta08 - 2026-12-21

- Lencana balasan baru tampil di daftar akun dan tab **Chat**. Aplikasi mendeteksi balasan di tiga sesi akun terakhir yang masih terbuka.
- Kartu grup menampilkan giliran, proses menjawab, persetujuan, dan balasan baru. Ketuk kartu untuk membaca jawaban, atau pilih **Buka Muse** untuk membuka halaman anggota.
- Ketuk notifikasi untuk membuka akun atau grup yang terkait.
- **Perbarui katalog** memuat produk Premium terbaru langsung dari aplikasi.

## [0.5.0] - 2026-12-21

- Grup menampilkan satu panel per anggota. Susunan baris dan kolom menyesuaikan jumlah anggota dan lebar layar.
- Hingga dua halaman asli Muse dapat tampil bersamaan saat obrolan grup anggota terbuka. Mode teks per anggota dan riwayat gabungan tetap tersedia.

## Android 0.1.0-beta07 - 2026-12-21

- Grup menampilkan kartu anggota dalam satu kolom dengan status dan ringkasan jawaban.
- Setelah putaran selesai, **Buka Muse** menampilkan halaman anggota dengan ruang lebih luas. Kembali ke grup mempertahankan draf dan posisi daftar selama grup terbuka.
- Pilih **Percakapan** untuk membaca riwayat gabungan.

## [0.4.0] - 2026-12-21

- Impor `.md` ke Prompt Cepat melalui koleksi atau katalog Premium. Satu file menjadi satu prompt, dengan pratinjau nama dan isi yang bisa diedit sebelum disimpan.
- File Markdown UTF-8 bisa berukuran hingga 256 KB. Pilih prompt yang tersimpan lewat `/` di chat.

## Android 0.1.0-beta06 - 2026-12-21

- Chat dibuka langsung di tampilan asli Muse. Chat teks dapat dibuka dari judul obrolan.
- Unduhan media menampilkan progres saat disiapkan dan disimpan. Pemilih simpan menyarankan folder Unduhan.
- Pengaturan VPN menyediakan panduan menyiapkan file WireGuard, menyambungkan ulang, dan kembali ke jaringan biasa.
- Chat menampilkan pengingat bahwa pembuatan video memerlukan VPN, baik VPN Muse Workspace maupun VPN dari aplikasi lain. Jika ditutup, pengingat tetap tersembunyi untuk semua akun.
- Pengaturan menampilkan catatan versi APK yang terpasang, termasuk saat offline.

## Android 0.1.0-beta05 - 2026-12-21

- Pengaturan memeriksa rilis APK di GitHub dan menawarkan tombol unduh saat ada versi baru. Pemasangan tetap dilakukan sendiri.

## Android 0.1.0-beta04 - 2026-12-21

- Impor `.md` ke Prompt Cepat melalui koleksi atau katalog Premium. Pratinjau dapat diedit sebelum disimpan, dan file Markdown UTF-8 bisa berukuran hingga 256 KB.

## Android 0.1.0-beta03 - 2026-12-20

- Daftar akun menampilkan sepuluh kotak kuota, termasuk saat data belum tersedia. Ketuk indikator untuk melihat rincian dan memperbarui satu akun.
- Filter aktif menampilkan jumlah hasil dan tombol untuk kembali ke semua akun.
- Menu akun dapat menghapus profil dari HP setelah konfirmasi. Dialog menampilkan grup yang terdampak.

## Android 0.1.0-beta02 - 2026-12-20

- Ketuk akun untuk membuka chat, ganti akun dari judul chat dan kembali ke daftar tanpa kehilangan filter.
- Impor WireGuard khusus Muse dengan konfirmasi Android dan jeda akses jika jalur gagal. Fitur ini masih eksperimental.
- Notifikasi hasil grup membedakan putaran lengkap dan jawaban yang belum tersedia.

## Android 0.1.0-beta01 - 2026-12-20

- Kartu Premium mengikuti warna dan ilustrasi api di web selama 14 hari pertama.
- Cadangan Android terenkripsi, pratinjau pemulihan dan ekspor teks ke Markdown.
- Skrip Muse dimuat saat diperlukan dan dipakai bersama antarsesi. Pemeriksaan chat lebih jarang saat tidak aktif.
- Build beta menonaktifkan debugging dan mempertahankan sertifikat uji alfa untuk migrasi.

## [0.3.0] - 2026-12-19

### Ditambahkan

- **Jelajahi.** Tab **Skills** menampilkan prompt dan skill berbayar. Daftarnya diambil dari `produk.json` di GitHub saat aplikasi dibuka, dan pembeliannya berlangsung di Lynk. Produk baru ditandai api selama 14 hari, dan menu **Skills** ikut menyala sampai produknya dilihat.
- **Saran update.** Aplikasi memeriksa rilis terbaru di GitHub dan menampilkan tautan unduhan bila versinya tertinggal. Pengunduhan dan pemasangan tetap dilakukan sendiri.

### Diubah

- Isi prompt cepat dan pesan tidak lagi dibatasi jumlah karakternya. Satu kiriman tetap paling besar sekitar 2 MB.

## [0.2.0] - 2026-12-19

### Ditambahkan

- **VPN khusus per akun.** Tiap akun bisa ikut VPN global, memakai file WireGuard atau proxy sendiri, atau dibuka tanpa VPN. Pengaturannya ada di **⋯ → Atur VPN** dan hanya bisa dibuka dari laptop. VPN khusus tetap berlaku walaupun VPN global mati.
- **Daftar tanpa VPN dulu.** Pilihan ini ada di dialog **Tambah akun** selama VPN global menyala.
- **Tombol Pakai VPN di layar waiting list Muse.** Akun pindah ke VPN tanpa dihapus dan tanpa login ulang. Bila VPN belum siap, akun tetap di waiting list.
- **Redeem kode per akun.** Kode disalin dan halaman Muse akun itu dibuka; penerimaannya tetap dilakukan sendiri.

### Diubah

- VPN yang lama sekarang disebut **VPN global**. Pengaturan yang sudah tersimpan tetap dipakai.
- Mengganti jalur VPN cukup memuat ulang halaman di jendela yang sama, dan akun lain tidak terganggu. Jendela yang dibuka saat belum ada VPN sama sekali masih ditutup dulu.

### Diperbaiki

- Layar login yang macet setelah **Continue** dimuat ulang sekali secara otomatis bila sesinya sudah sah.
- Jendela Muse tetap tersambung ke jalur yang benar setelah wireproxy dinyalakan ulang.
- Tombol **Diskusikan** di grup tetap terlihat, redup sampai ada jawaban.
- Program tidak lagi membuka jendela konsol.

### Keamanan

- Saat jalur berganti, semua sambungan lama diputus. Bila VPN mati, sambungan ditolak dan tidak kembali ke internet biasa.
- Isi VPN khusus disegel dengan akun Windows dan tidak pernah dikirim ke web. Pengaturan yang rusak menutup jalur akun itu.
- Perpindahan halaman yang ditolak dicatat nama host-nya saja, tanpa alamat lengkap yang bisa memuat token.

## [0.1.0] - 2026-12-16

Rilis pertama untuk Windows 10 dan 11.

### Ditambahkan

- Banyak akun Muse dengan sesi terpisah, pemantauan kuota, dan lanjut obrolan di akun lain.
- Halaman Muse asli di web, ditambah mode teks untuk internet lambat.
- Obrolan grup dengan sebutan `@` dan **Diskusikan** selama 1 sampai 3 putaran.
- Skills, prompt cepat, tugas terjadwal, ekspor obrolan, notifikasi Windows, dan backup terenkripsi.
- VPN khusus jendela Muse lewat WireGuard atau proxy.

[0.6.0]: https://github.com/ncholis/muse-workspace/compare/v0.5.0...v0.6.0
[0.5.0]: https://github.com/ncholis/muse-workspace/compare/v0.4.0...v0.5.0
[0.4.0]: https://github.com/ncholis/muse-workspace/compare/v0.3.0...v0.4.0
[0.3.0]: https://github.com/ncholis/muse-workspace/compare/v0.2.0...v0.3.0
[0.2.0]: https://github.com/ncholis/muse-workspace/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/ncholis/muse-workspace/releases/tag/v0.1.0
