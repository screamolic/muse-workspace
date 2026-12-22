'use strict';

const $ = (id) => document.getElementById(id);
const STALE_MS = 15 * 60 * 1000;
const ERRORS = {
  perlu_login: 'Sesi Muse berakhir. Login lagi di laptop.',
  halaman_berubah: 'Halaman Muse tidak terbaca. Coba lagi, atau buka di laptop.',
  waktu_habis: 'Muse terlalu lama menjawab. Coba lagi.',
  tidak_ada_akun_lain: 'Belum ada akun lain yang sudah login dan masih punya kuota.',
  tidak_ditemukan: 'Data itu sudah tidak ada.',
  isian_tidak_sah: 'Isian kosong atau terlalu panjang.',
  skill_tidak_sah: 'Bukan SKILL.md yang sah: perlu frontmatter dengan name.',
  kode_salah: 'Kode salah atau kedaluwarsa. Buat kode baru di laptop.',
  kata_sandi_pendek: 'Kata sandi minimal 12 karakter.',
  kata_sandi_salah: 'Kata sandi salah atau file rusak.',
  bukan_backup: 'Itu bukan file backup muse-workspace.',
  hanya_di_laptop: 'Ini hanya bisa dilakukan dari browser di laptop.',
  gagal_menyimpan: 'Laptop gagal menyimpan. Periksa sisa ruang disk.',
  putus: 'Laptop tidak terjangkau.',
  tidak_dijawab: 'Muse tidak menjawab. Pesannya mungkin tidak sampai; coba kirim lagi.',
  vpn_belum_diatur: 'Isi dulu file WireGuard, alamat proxy, atau tautan VMess/VLESS-nya.',
  vpn_tidak_sah: 'File WireGuard tidak sah. Pilih file .conf asli dari penyedia VPN.',
  proxy_tidak_sah: 'Alamat proxy harus seperti socks5://127.0.0.1:1080, tanpa nama pengguna dan kata sandi.',
  vpn_mati: 'VPN tidak tersambung, jadi Muse tidak dibuka. Periksa VPN di Pengaturan.',
  negara_lain: 'VPN keluar dari negara yang salah, jadi Muse tidak dibuka. Periksa VPN di Pengaturan.',
  wireproxy_tidak_ada: 'Program wireproxy belum terpasang. Pasang lewat Atur VPN.',
  xray_tidak_ada: 'Program Xray belum terpasang. Pasang lewat Atur VPN.',
  xray_tidak_sah: 'Tautan VMess/VLESS tidak sah. Tempel satu tautan penuh dari penyedia.',
  sibuk: 'Akun sedang dipakai. Coba lagi sebentar.',
  sibuk: 'Akun sedang dipakai. Coba lagi sebentar.',
  unduhan_gagal: 'Unduhan gagal. Periksa internet dan ruang disk, lalu coba lagi.',
  checksum_berbeda: 'File unduhan tidak cocok dengan yang seharusnya, jadi dibuang.',
  anggota_kurang: 'Grup butuh 2 sampai 6 anggota.',
  belum_ada_jawaban: 'Belum ada jawaban untuk didiskusikan. Kirim pesan dulu.',
  bukan_anggota: 'Anggota yang dipilih sudah tidak ada di grup. Pilih lagi.',
  agen_tidak_ada: 'Programnya tidak ditemukan di laptop. Pasang dulu, lalu nyalakan ulang muse-workspace.',
  alamat_api_tidak_sah: 'Isi alamat API dan modelnya. Alamat harus https, kecuali yang berjalan di laptop ini.',
  model_tidak_sah: 'Nama model tidak sah.',
  kunci_rusak: 'Kunci API tidak bisa dibaca. Isi ulang kuncinya.',
  folder_tidak_ada: 'Folder itu tidak ditemukan.',
  grup_masih_menjawab: 'Grup masih menjawab pesan sebelumnya.',
  dipakai_grup: 'Akun ini sedang menjawab untuk grup. Tunggu sampai selesai.',
  obrolan_grup_tertutup: 'Obrolan grup di akun ini sudah ditutup. Kirim pesan baru ke grup untuk memulainya lagi.',
  obrolan_berpindah: 'Halaman Muse berpindah ke obrolan lain sebelum jawabannya selesai. Kirim lagi.',
  kurang_jawaban: 'Tidak disimpulkan karena jawaban yang masuk kurang dari dua.',
  dihentikan: 'Dihentikan.',
  terputus: 'Terputus karena muse-workspace dimatikan.',
  siaran_penuh: 'Sudah ada dua tampilan Muse yang terbuka. Tutup salah satunya, atau pakai Mode teks.',
  dipindah: 'Tampilan ini sedang dibuka di tempat lain.',
};

let state = { accounts: [], skills: [], devices: [], groups: [], prompts: [], agents: [], network: { enabled: false, kind: 'wireguard', country: 'US' }, account_networks: {}, mute: false, local: false };
let current = localStorage.getItem('akun');
let tagFilter = null;
/** Draf per akun, agar pesan tidak terkirim ke akun yang salah setelah berpindah. */
const drafts = {};
const busy = new Set();
const waitingLogin = new Set();

const message = (e) => ERRORS[e.code] ?? detail(e.code) ?? `Terjadi kesalahan (${e.code ?? e.message}).`;

/** Penjelasan galat dari AI lain. */
const detail = (code) => (code?.startsWith('agen: ') ? `Gagal: ${code.slice(6)}` : undefined);

async function request(method, path, body) {
  let res;
  try {
    res = await fetch(`/api${path}`, {
      method,
      headers: body === undefined ? {} : { 'Content-Type': 'application/json' },
      body: body === undefined ? undefined : JSON.stringify(body),
    });
  } catch (_) {
    throw Object.assign(new Error('putus'), { code: 'putus' });
  }
  if (res.ok) return res;
  const code = (await res.json().catch(() => ({}))).error ?? (res.status >= 500 ? 'putus' : String(res.status));
  if (code === 'belum_terhubung') screen('kode');
  throw Object.assign(new Error(code), { code });
}
const api = async (method, path, body) => (await request(method, path, body)).json();

/** Membuat elemen. Teks selalu masuk sebagai teks, tidak pernah sebagai HTML. */
function h(tag, props = {}, ...children) {
  const el = Object.assign(document.createElement(tag), props);
  el.append(...children.filter((c) => c !== null && c !== undefined));
  return el;
}

let toastTimer;
function toast(text) {
  $('toast').textContent = text;
  $('toast').classList.add('show');
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => $('toast').classList.remove('show'), 5000);
}
const guard = (action) => async (...args) => {
  try { await action(...args); } catch (e) { toast(message(e)); }
};

function screen(name) { document.body.dataset.screen = name; }
function go(tab) {
  if (tab !== 'grup') closeGroupViews();
  document.body.dataset.tab = tab;
  if (tab === 'skills') { markProducts(); loadProducts(); }
  const activeTab = wide.matches && tab === 'akun' ? 'chat' : tab;
  for (const b of document.querySelectorAll('nav button')) {
    if (b.dataset.tab === activeTab) b.setAttribute('aria-current', 'page');
    else b.removeAttribute('aria-current');
  }
  resumeLive();
  pollGroup();
}
const wide = matchMedia('(min-width: 860px)');
const chatVisible = () => document.visibilityState === 'visible' && document.body.dataset.screen === 'siap' &&
  (document.body.dataset.tab === 'chat' || (wide.matches && document.body.dataset.tab === 'akun'));
const groupVisible = () => document.visibilityState === 'visible' && document.body.dataset.screen === 'siap' && document.body.dataset.tab === 'grup';

// --- Dialog ---

/** Membuka formulir. `submit` yang gagal menampilkan galat dan membiarkan isian tetap ada. */
function ask({ title, ok, danger, body, submit }) {
  $('dialog-title').textContent = title;
  $('dialog-ok').textContent = ok;
  $('dialog-ok').classList.toggle('danger', Boolean(danger));
  $('dialog-body').replaceChildren(...body);
  $('dialog-error').textContent = '';
  $('dialog').querySelector('form').onsubmit = async (e) => {
    e.preventDefault();
    $('dialog-ok').disabled = true;
    try {
      await submit();
      $('dialog').close();
    } catch (err) {
      $('dialog-error').textContent = err.text ?? message(err);
    } finally {
      $('dialog-ok').disabled = false;
    }
  };
  $('dialog').showModal();
}
$('dialog-cancel').onclick = () => $('dialog').close();

function field(label, props = {}, tag = 'input') {
  const input = h(tag, { id: `f-${label.replace(/\W/g, '')}`, ...props });
  return { input, nodes: [h('label', { htmlFor: input.id, textContent: label }), input] };
}
const fail = (text) => { throw Object.assign(new Error(text), { text }); };

function fold(hidden) {
  $('app').classList.toggle('folded', hidden);
  $('fold').ariaExpanded = String(!hidden);
  $('fold').title = $('fold').ariaLabel = hidden ? 'Tampilkan daftar akun' : 'Sembunyikan daftar akun';
}
$('fold').onclick = () => {
  fold(!$('app').classList.contains('folded'));
  localStorage.setItem('panel-tertutup', String($('app').classList.contains('folded')));
};
fold(localStorage.getItem('panel-tertutup') === 'true');
