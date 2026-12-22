// --- Pengaturan ---

function renderSettings() {
  $('add-device').hidden = !state.local;
  $('local-only').hidden = !state.local;
  $('remote-note').hidden = state.local;
  $('notify').checked = !state.mute;
  $('alert-session').checked = state.alert_session_expired ?? true;
  $('quota-alert').value = state.quota_alert_percent ?? 0;
  $('devices').replaceChildren(...state.devices.map((d) => h('li', {},
    h('div', {}, h('b', { textContent: d.name }), h('p', { textContent: `${d.current ? 'Perangkat ini, t' : 'T'}erhubung ${new Date(d.created_at_ms).toLocaleDateString('id-ID', { dateStyle: 'long' })}` })),
    h('button', { className: 'danger', textContent: 'Cabut akses', onclick: () => removeDevice(d) }))));
}
const saveAlerts = guard(async () => {
  const quota_alert_percent = Math.min(100, Math.max(0, Number($('quota-alert').value) || 0));
  const alert_session_expired = $('alert-session').checked;
  await api('PATCH', '/settings', { mute: !$('notify').checked, quota_alert_percent, alert_session_expired });
  state.quota_alert_percent = quota_alert_percent;
  state.alert_session_expired = alert_session_expired;
});
$('alert-session').onchange = saveAlerts;
$('quota-alert').onchange = saveAlerts;

const HEALTH_LABEL = { sehat: 'Sehat', perlu_login: 'Sesi berakhir', vpn_gagal: 'VPN gagal', gagal: 'Tidak terbaca' };
$('healthcheck').onclick = guard(async (e) => {
  const button = e.currentTarget;
  button.disabled = true;
  const out = $('health-result');
  out.textContent = 'Memeriksa semua akun…';
  try {
    const rows = await api('POST', '/accounts/healthcheck');
    const bad = rows.filter((r) => r.status !== 'sehat');
    out.textContent = bad.length
      ? bad.map((r) => `${r.alias}: ${HEALTH_LABEL[r.status] ?? r.status} — ${r.detail}`).join(' ')
      : `Semua ${rows.length} akun sehat.`;
    await reloadVpn();
    if (bad.length) toast(`Periksa semua akun: ${bad.length} bermasalah (${bad.map((r) => r.alias).join(', ')}).`);
  } finally {
    button.disabled = false;
  }
});

$('notify').onchange = guard(async () => {
  const mute = !$('notify').checked;
  try {
    await api('PATCH', '/settings', { mute });
    state.mute = mute;
  } finally {
    $('notify').checked = !state.mute;
  }
});

$('theme').value = localStorage.getItem('tema') ?? 'light dark';
const systemDark = matchMedia('(prefers-color-scheme: dark)');
function applyTheme() {
  const theme = $('theme').value;
  document.documentElement.style.colorScheme = theme;
  const dark = theme === 'dark' || (theme === 'light dark' && systemDark.matches);
  const button = $('change-theme');
  button.dataset.next = dark ? 'light' : 'dark';
  button.replaceChildren(icon(dark ? 'light' : 'dark'));
  button.ariaLabel = button.title = dark ? 'Gunakan tema terang' : 'Gunakan tema gelap';
  document.querySelector('meta[name="theme-color"]').content = dark ? '#1e211f' : '#f6f6f3';
}
systemDark.addEventListener('change', applyTheme);
$('change-theme').onclick = () => {
  $('theme').value = $('change-theme').dataset.next;
  $('theme').onchange();
};
$('theme').onchange = () => { localStorage.setItem('tema', $('theme').value); applyTheme(); };
applyTheme();

function renderVpn() {
  const n = state.network;
  $('vpn-status').textContent = n.enabled ? `Menyala${n.country ? `, hanya lewat ${n.country}` : ''}.` : n.configured ? 'Mati. Muse memakai internet biasa.' : 'Belum diatur.';
  $('test-vpn').hidden = !n.enabled;
  $('toggle-vpn').hidden = !n.configured;
  $('toggle-vpn').textContent = n.enabled ? 'Matikan' : 'Nyalakan';
}
async function saveVpn(change) {
  const { enabled, kind, country } = state.network;
  await api('PUT', '/network', { enabled, kind, country, ...change });
  await reloadVpn();
}
async function reloadVpn() {
  const fresh = await api('GET', '/state');
  Object.assign(state, { network: fresh.network, account_networks: fresh.account_networks, accounts: fresh.accounts });
  renderVpn();
  renderAccounts();
  renderChatHead();
}
async function showExit(path, name) {
  const { ip, country } = await api('POST', `${path}/test`);
  toast(`${name} tersambung. Muse melihat Anda dari ${country} dengan alamat ${ip}.`);
}
const testVpn = guard(async () => {
  $('test-vpn').disabled = true;
  $('vpn-status').textContent = 'Menguji…';
  try {
    await showExit('/network', 'VPN global');
    renderVpn();
  } catch (e) {
    renderVpn();
    throw e;
  } finally {
    $('test-vpn').disabled = false;
  }
});
$('test-vpn').onclick = testVpn;
$('toggle-vpn').onclick = guard(async () => {
  if (!state.network.enabled) {
    await saveVpn({ enabled: true });
    return testVpn();
  }
  ask({
    title: 'Matikan VPN global?', ok: 'Matikan VPN', danger: true,
    body: [h('p', { textContent: 'Akun yang ikut VPN global akan dibuka lewat internet biasa, sehingga Muse melihat alamat Anda yang sebenarnya. VPN khusus akun tetap menyala.' })],
    submit: () => saveVpn({ enabled: false }),
  });
});
/** Isian satu VPN, dipakai VPN global dan VPN khusus akun. `n` kosong bila belum pernah diatur. */
function vpnForm(n) {
  const kind = field('Jenis', {}, 'select');
  kind.input.append(h('option', { value: 'wireguard', textContent: 'File WireGuard (.conf)' }), h('option', { value: 'proxy', textContent: 'Proxy SOCKS5 atau HTTP' }), h('option', { value: 'xray', textContent: 'Tautan VMess/VLESS' }));
  kind.input.value = n?.kind ?? 'wireguard';
  const file = field('File dari penyedia VPN', { type: 'file', accept: '.conf' });
  const proxy = field('Alamat proxy', { placeholder: 'socks5://127.0.0.1:1080' });
  const link = field('Tautan VMess/VLESS', { placeholder: 'vless://…@host:443?security=tls&type=tcp' });
  const country = field('Kode negara yang wajib', { value: n ? n.country : 'US', maxLength: 2, placeholder: 'Kosongkan agar tidak diperiksa' });
  const note = h('p', { className: 'meta' });
  const adapt = () => {
    const wg = kind.input.value === 'wireguard';
    const xr = kind.input.value === 'xray';
    for (const el of file.nodes) el.hidden = !wg;
    for (const el of proxy.nodes) el.hidden = wg || xr;
    for (const el of link.nodes) el.hidden = !xr;
    note.textContent = [
      wg && !state.network.installed ? 'Saat disimpan, program wireproxy 1.1.3 (sekitar 4 MB) diunduh dari GitHub dan checksum-nya diperiksa.' : '',
      xr && !state.network.xray_installed ? 'Saat disimpan, program Xray 26.11.9 (sekitar 17 MB) diunduh dari GitHub dan checksum-nya diperiksa. Tempel satu tautan vmess:// atau vless://.' : '',
      n && n.kind === kind.input.value ? 'Kosongkan isian untuk memakai yang sudah tersimpan.' : '',
      'Isinya disegel dengan akun Windows Anda. Negara diperiksa lewat cloudflare.com.',
    ].filter(Boolean).join(' ');
  };
  kind.input.onchange = adapt;
  adapt();
  return {
    nodes: [...kind.nodes, ...file.nodes, ...proxy.nodes, ...link.nodes, ...country.nodes], note,
    read: async () => {
      const wg = kind.input.value === 'wireguard';
      const xr = kind.input.value === 'xray';
      const config = wg ? (await file.input.files[0]?.text()) ?? '' : xr ? link.input.value : proxy.input.value;
      if (wg && !state.network.installed) {
        $('dialog-error').textContent = 'Mengunduh wireproxy…';
        await api('POST', '/network/install');
        state.network.installed = true;
        $('dialog-error').textContent = '';
      }
      if (xr && !state.network.xray_installed) {
        $('dialog-error').textContent = 'Mengunduh Xray…';
        await api('POST', '/network/install-xray');
        state.network.xray_installed = true;
        $('dialog-error').textContent = '';
      }
      return { kind: kind.input.value, country: country.input.value, config };
    },
  };
}

$('edit-vpn').onclick = () => {
  const n = state.network;
  const form = vpnForm(n.configured ? n : null);
  const accounts = state.accounts.filter((a) => !state.account_networks[a.id]);
  const boxes = accounts.map((a) => h('input', { type: 'checkbox', checked: n.configured && !a.direct }));
  ask({
    title: 'VPN global', ok: 'Simpan dan nyalakan', body: [...form.nodes,
      h('label', { textContent: 'Akun yang ikut VPN global' }), ...boxes.map((b, i) => h('label', { className: 'check' }, b, accounts[i].alias)),
      h('p', { className: 'meta', textContent: 'Akun dengan VPN khusus tidak ada di daftar ini. Aturannya ada di ⋯ pada akun, lalu Atur VPN.' }), form.note],
    submit: async () => {
      if (boxes.length && !boxes.some((b) => b.checked)) fail('Pilih minimal satu akun yang ikut VPN global.');
      const change = await form.read();
      // Pengecualian disimpan lebih dulu, agar akun lain tidak sempat dibuka lewat VPN.
      for (const [i, a] of accounts.entries()) {
        if (a.direct === boxes[i].checked) put(await api('PATCH', `/accounts/${a.id}`, { direct: !boxes[i].checked }));
      }
      await saveVpn({ enabled: true, ...change });
      testVpn();
    },
  });
};

/** Memilih jalur satu akun: ikut VPN global, VPN khusus, atau tanpa VPN. */
function editAccountVpn(a) {
  const own = state.account_networks[a.id];
  const path = `/accounts/${a.id}/network`;
  const form = vpnForm(own);
  const route = field('Jalur akun ini', {}, 'select');
  const global = state.network.enabled ? `VPN ${state.network.country}`.trim() : 'mati, memakai internet biasa';
  route.input.append(h('option', { value: 'global', textContent: `Ikut VPN global (${global})` }),
    h('option', { value: 'own', textContent: 'VPN khusus akun ini' }), h('option', { value: 'direct', textContent: 'Tanpa VPN' }));
  route.input.value = a.direct ? 'direct' : own ? 'own' : 'global';
  const fields = h('div', {}, ...form.nodes, form.note,
    h('p', { className: 'meta', textContent: 'Pakai file yang berbeda untuk tiap akun. Satu file WireGuard yang dipakai bersamaan membuat sambungannya terputus-putus.' }));
  const warning = h('p', { className: 'meta', textContent: 'Muse akan melihat alamat internet laptop Anda yang sebenarnya.' });
  const adapt = () => {
    fields.hidden = route.input.value !== 'own';
    warning.hidden = route.input.value !== 'direct' && (route.input.value !== 'global' || state.network.enabled);
  };
  route.input.onchange = adapt;
  adapt();
  ask({
    title: `VPN untuk ${a.alias}`, ok: 'Simpan', body: [...route.nodes, fields, warning],
    submit: async () => {
      const choice = route.input.value;
      if (choice === 'own') await api('PUT', path, await form.read());
      else if (choice === 'direct') await api('PATCH', `/accounts/${a.id}`, { direct: true });
      else await api('DELETE', path);
      await reloadVpn();
      pollSoon();
      if (choice === 'own') guard(showExit)(path, a.alias);
    },
  });
}

const KINDS = { claude: 'Claude Code', codex: 'Codex', api: 'API kompatibel OpenAI' };
function renderAgents() {
  $('agents').replaceChildren(...state.agents.map((a) => h('li', {},
    h('div', {}, h('b', { textContent: a.name }), h('p', { textContent: [KINDS[a.kind], a.model, a.base_url].filter(Boolean).join(' · ') })),
    h('button', { textContent: 'Uji', onclick: (e) => testAgent(a, e.currentTarget) }),
    h('button', { textContent: 'Ubah', onclick: () => editAgent(a) }),
    h('button', { className: 'danger', textContent: 'Hapus', onclick: () => removeAgent(a) }))));
}
const testAgent = guard(async (a, button) => {
  button.disabled = true;
  button.textContent = 'Menguji…';
  try {
    const { reply } = await api('POST', `/agents/${a.id}/test`);
    toast(`${a.name} menjawab: ${reply}`);
  } finally {
    button.disabled = false;
    button.textContent = 'Uji';
  }
});
function editAgent(a) {
  const kind = field('Jenis', {}, 'select');
  kind.input.append(...Object.entries(KINDS).map(([value, textContent]) => h('option', { value, textContent })));
  kind.input.value = a?.kind ?? 'claude';
  const name = field('Nama', { required: true, maxLength: 40, value: a?.name ?? '', placeholder: 'Misalnya Claude' });
  const url = field('Alamat API', { value: a?.base_url ?? '', placeholder: 'https://api.deepseek.com/v1' });
  const model = field('Model', { value: a?.model ?? '', maxLength: 100 });
  const key = field('Kunci API', { type: 'password', autocomplete: 'off', placeholder: a?.has_key ? 'Tersimpan. Isi untuk mengganti.' : 'Kosongkan bila tidak perlu' });
  const note = h('p', { className: 'meta' });
  const adapt = () => {
    const isApi = kind.input.value === 'api';
    for (const el of [...url.nodes, ...key.nodes]) el.hidden = !isApi;
    model.input.placeholder = isApi ? 'deepseek-chat' : 'Kosongkan untuk model bawaan';
    note.textContent = isApi ? 'Kunci disegel dengan akun Windows Anda. Mengganti alamat berarti mengisi kuncinya lagi.'
      : `Memakai ${KINDS[kind.input.value]} yang sudah terpasang dan login di laptop ini. Alat pembaca file dimatikan.`;
  };
  kind.input.onchange = adapt;
  adapt();
  ask({
    title: a ? `Ubah ${a.name}` : 'Tambah AI', ok: 'Simpan', body: [...kind.nodes, ...name.nodes, ...url.nodes, ...model.nodes, ...key.nodes, note],
    submit: async () => {
      const body = { kind: kind.input.value, name: name.input.value, base_url: url.input.value, model: model.input.value, key: key.input.value };
      const saved = a ? await api('PUT', `/agents/${a.id}`, body) : await api('POST', '/agents', body);
      state.agents = a ? state.agents.map((x) => (x.id === a.id ? saved : x)) : [...state.agents, saved];
      renderAgents();
      renderGroups();
    },
  });
}
function removeAgent(a) {
  ask({
    title: `Hapus ${a.name}?`, ok: 'Hapus AI', danger: true, body: [h('p', { textContent: 'AI ini keluar dari semua grup, dan kuncinya dihapus dari laptop.' })],
    submit: async () => {
      await api('DELETE', `/agents/${a.id}`);
      state.agents = state.agents.filter((x) => x.id !== a.id);
      for (const g of state.groups) g.members = g.members.filter((m) => m !== a.id);
      renderAgents();
      renderGroups();
    },
  });
}
$('add-agent').onclick = () => editAgent(null);

function removeDevice(d) {
  ask({
    title: `Cabut akses ${d.name}?`, ok: 'Cabut akses', danger: true,
    body: [h('p', { textContent: d.current ? 'Anda sedang memakai perangkat ini. Anda perlu kode baru untuk masuk lagi.' : 'Perangkat itu perlu kode baru untuk masuk lagi.' })],
    submit: async () => {
      await api('DELETE', `/devices/${d.id}`);
      if (d.current) return screen('kode');
      state.devices = state.devices.filter((x) => x.id !== d.id);
      renderSettings();
    },
  });
}
$('add-device').onclick = guard(async () => {
  const { code, url, qr } = await api('POST', '/pairing');
  const box = $('pairing');
  box.hidden = false;
  const typed = h('strong', { textContent: `${code.slice(0, 4)}-${code.slice(4)}` });
  if (!url) {
    box.replaceChildren(
      h('p', { textContent: `Untuk browser lain di laptop ini, buka ${location.origin} dan ketik kode ini. Berlaku 10 menit untuk satu perangkat.` }), typed,
      h('p', { textContent: 'Untuk HP, Tailscale harus aktif. Buka Tailscale di laptop, login, lalu tekan tombol di atas lagi setelah 30 detik.' }));
    return;
  }
  box.replaceChildren(
    h('p', { textContent: 'Di HP, aktifkan Tailscale dengan akun yang sama, lalu pindai kode ini dengan kamera. Berlaku 10 menit untuk satu perangkat.' }),
    h('img', { src: `data:image/svg+xml,${encodeURIComponent(qr)}`, alt: 'Kode QR untuk menghubungkan perangkat' }),
    typed,
    h('p', { textContent: `Atau buka ${new URL(url).origin} dan ketik kode di atas.` }));
});

$('backup').onclick = () => {
  const pass = field('Kata sandi backup', { type: 'password', required: true, minLength: 12, autocomplete: 'new-password' });
  const again = field('Ulangi kata sandi', { type: 'password', required: true, autocomplete: 'new-password' });
  ask({
    title: 'Buat backup', ok: 'Buat dan unduh',
    body: [h('p', { textContent: 'Minimal 12 karakter. Kata sandi yang lupa tidak bisa dipulihkan.' }), ...pass.nodes, ...again.nodes],
    submit: async () => {
      if (pass.input.value !== again.input.value) fail('Kedua kata sandi tidak sama.');
      const res = await request('POST', '/backup', { passphrase: pass.input.value });
      const link = h('a', { href: URL.createObjectURL(await res.blob()), download: `muse-workspace-${new Date().toISOString().slice(0, 10)}.mwb` });
      link.click();
      setTimeout(() => URL.revokeObjectURL(link.href), 60000);
      const missing = Number(res.headers.get('x-sesi-gagal'));
      toast(missing ? `Backup dibuat, tetapi sesi ${missing} akun tidak terbaca dan perlu login ulang nanti.` : 'Backup dibuat.');
    },
  });
};
$('restore').onclick = () => {
  const file = field('File backup', { type: 'file', required: true, accept: '.mwb' });
  const pass = field('Kata sandi backup', { type: 'password', required: true, autocomplete: 'off' });
  ask({
    title: 'Pulihkan backup', ok: 'Pulihkan',
    body: [h('p', { textContent: 'Akun dari backup ditambahkan sebagai akun baru. Akun yang sudah ada tidak berubah.' }), ...file.nodes, ...pass.nodes],
    submit: async () => {
      const data = await new Promise((resolve, reject) => {
        const reader = new FileReader();
        reader.onload = () => resolve(reader.result.split(',')[1] ?? '');
        reader.onerror = () => reject(reader.error);
        reader.readAsDataURL(file.input.files[0]);
      });
      const { accounts, sessions } = await api('POST', '/restore', { passphrase: pass.input.value, file: data });
      await load();
      toast(`${accounts} akun dipulihkan, ${sessions} dengan sesi login.`);
    },
  });
};
