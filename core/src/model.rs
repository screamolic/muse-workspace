use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Account {
    pub id: String,
    pub alias: String,
    pub tags: Vec<String>,
    pub pinned: bool,
    /// `None` berarti belum pernah diperiksa.
    pub logged_in: Option<bool>,
    pub quota: Option<Quota>,
    /// `None` berarti belum pernah dibaca.
    pub tasks: Option<TaskList>,
    /// Tetap memakai internet biasa walaupun VPN dinyalakan.
    pub direct: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TaskList {
    pub items: Vec<Task>,
    pub updated_at_ms: i64,
}

/// Tugas terjadwal, dengan teks seperti yang ditampilkan Muse.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Task {
    pub title: String,
    /// Jadwal berikutnya, misalnya `in 15 min`.
    pub next: String,
    /// Pengulangan, misalnya `Every 30 minutes`.
    pub repeat: String,
    pub paused: bool,
}

/// Pesan siap pakai.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Prompt {
    pub id: String,
    pub name: String,
    pub text: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Quota {
    pub plan_label: String,
    pub plan_value: String,
    pub plan_used_percent: Option<u8>,
    pub reset_text: Option<String>,
    pub extra_value: Option<String>,
    pub extra_used_percent: Option<u8>,
    pub updated_at_ms: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Skill {
    pub id: String,
    pub name: String,
    pub description: String,
    pub content: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub token_hash: String,
    pub created_at_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Data {
    pub accounts: Vec<Account>,
    pub skills: Vec<Skill>,
    pub devices: Vec<Device>,
    pub groups: Vec<Group>,
    pub prompts: Vec<Prompt>,
    pub agents: Vec<Agent>,
    /// VPN global.
    pub network: Network,
    /// VPN khusus per akun, dengan ID akun sebagai kunci. Dipakai walaupun VPN global mati.
    pub account_networks: BTreeMap<String, Network>,
    /// Notifikasi Windows dimatikan.
    pub mute: bool,
    /// Ambang peringatan kuota: persen terpakai paket (0-100). 0 = peringatan kuota dimatikan.
    #[serde(default)]
    pub quota_alert_percent: u8,
    /// Beritahu bila sesi login sebuah akun berakhir (terdeteksi saat kuota diperbarui).
    #[serde(default = "default_true")]
    pub alert_session_expired: bool,
}

/// `true` untuk `alert_session_expired`, agar data lama tanpa field ini tetap aktif.
fn default_true() -> bool {
    true
}

impl Default for Data {
    fn default() -> Self {
        Self {
            accounts: Vec::new(),
            skills: Vec::new(),
            devices: Vec::new(),
            groups: Vec::new(),
            prompts: Vec::new(),
            agents: Vec::new(),
            network: Network::default(),
            account_networks: BTreeMap::new(),
            mute: false,
            quota_alert_percent: 0,
            alert_session_expired: true,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NetworkKind {
    #[default]
    WireGuard,
    Proxy,
    /// Tautan vmess:// atau vless:// yang diterjemahkan Xray menjadi SOCKS5 lokal.
    Xray,
}

/// Jalur jaringan untuk jendela Muse.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Network {
    pub enabled: bool,
    pub kind: NetworkKind,
    /// Kode negara dua huruf; kosong berarti tidak diperiksa.
    pub country: String,
    /// Alamat proxy, isi file WireGuard, atau tautan vmess/vless, disegel dengan akun Windows.
    pub sealed_config: String,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AgentKind {
    /// API yang kompatibel dengan OpenAI.
    #[default]
    Api,
    Claude,
    Codex,
}

/// Anggota grup selain akun Muse.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Agent {
    pub id: String,
    pub name: String,
    pub kind: AgentKind,
    pub base_url: String,
    /// Kosong berarti model bawaan alatnya.
    pub model: String,
    /// Kunci API yang disegel dengan akun Windows.
    pub sealed_key: String,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GroupMode {
    /// Semua anggota menjawab bersamaan.
    #[default]
    Parallel,
    /// Semua menjawab, lalu anggota pertama menyimpulkan.
    Review,
    /// Bergiliran, masing-masing melanjutkan jawaban sebelumnya.
    Relay,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ReplyStatus {
    #[default]
    Waiting,
    Answering,
    Done,
    Failed,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GroupMessage {
    pub id: String,
    /// `None` untuk pesan pemilik.
    pub account_id: Option<String>,
    pub name: String,
    pub text: String,
    /// Kesimpulan pada mode tinjau.
    pub summary: bool,
    pub status: ReplyStatus,
    pub error: Option<String>,
    pub created_at_ms: i64,
    /// ID anggota yang diminta menjawab. Kosong berarti semua.
    pub to: Vec<String>,
    /// ID anggota yang sudah menerima pesan ini.
    pub seen_by: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Group {
    pub id: String,
    pub name: String,
    pub mode: GroupMode,
    /// ID akun Muse atau `Agent`, menurut urutan giliran.
    pub members: Vec<String>,
    pub messages: Vec<GroupMessage>,
}
