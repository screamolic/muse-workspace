use crate::{
    net::{Exit, NetError, Routes},
    view::View,
};
use muse_core::{
    alert::Alert,
    backup::SavedCookie,
    model::{Quota, Task},
};
use serde::Serialize;
use std::future::Future;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum EngineError {
    /// Sesi Muse habis atau belum pernah login.
    NeedsLogin,
    /// Halaman Muse tidak lagi sesuai dengan skrip pembaca.
    PageChanged,
    Timeout,
    /// Terlalu banyak siaran sekaligus.
    Busy,
    /// Akun sedang menjawab untuk grup.
    InGroup,
    /// Obrolan sampingan milik grup tidak lagi terbuka di akun ini.
    GroupClosed,
    /// Halaman berpindah ke obrolan lain selagi jawaban grup ditunggu.
    Moved,
    /// Pesan terkirim dari halaman, tetapi Muse tidak mulai menjawab.
    NoReaction,
    /// Jalur VPN tidak siap, jadi Muse sengaja tidak dibuka.
    Network(NetError),
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Chat {
    pub working: bool,
    pub pending_approval: bool,
    pub messages: Vec<Message>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Message {
    pub id: String,
    pub role: String,
    pub text: String,
}

pub struct ActivityAlert {
    pub account: String,
    pub group: Option<String>,
    pub event: Alert,
    pub seen: bool,
}

type Reply<T> = Result<T, EngineError>;

/// Pemegang sesi Muse. Dipisah sebagai trait agar API dapat diuji tanpa jendela.
pub trait Engine: Send + Sync + 'static {
    type View: View;

    /// Menyiarkan halaman akun. Penonton baru menggantikan yang lama.
    /// Dengan `group`, yang disiarkan obrolan grup itu, dan hanya bila masih terbuka.
    fn view(&self, id: &str, group: Option<&str>) -> impl Future<Output = Reply<Self::View>> + Send;
    /// Akun yang menunggu persetujuan pemilik selagi menjawab `group`.
    fn approvals(&self, group: &str) -> Vec<String>;
    fn quota(&self, id: &str) -> impl Future<Output = Reply<Quota>> + Send;
    fn read(&self, id: &str) -> impl Future<Output = Reply<Chat>> + Send;
    fn send(&self, id: &str, text: &str) -> impl Future<Output = Reply<()>> + Send;
    /// Memakai jalur baru. Hanya jendela yang jalurnya berubah yang dimuat ulang, atau ditutup bila tidak bisa.
    fn set_network(&self, routes: Routes) -> impl Future<Output = ()> + Send;
    /// Akun tanpa VPN yang tombol Pakai VPN-nya baru ditekan di halaman waiting list.
    fn vpn_requests(&self) -> impl Future<Output = Vec<String>> + Send;
    /// Menguji VPN yang berlaku untuk satu akun, atau VPN global bila `None`.
    fn test_network(&self, id: Option<&str>) -> impl Future<Output = Reply<Exit>> + Send;
    fn install_vpn(&self) -> impl Future<Output = Reply<()>> + Send;
    fn install_xray(&self) -> impl Future<Output = Reply<()>> + Send;
    fn vpn_installed(&self) -> bool;
    fn xray_installed(&self) -> bool;
    /// Menambahkan teks ke kotak pesan Muse tanpa mengirimnya.
    fn fill(&self, id: &str, text: &str) -> impl Future<Output = Reply<()>> + Send;
    /// Seluruh obrolan yang sedang terbuka, termasuk pesan lama.
    fn export(&self, id: &str) -> impl Future<Output = Reply<Vec<Message>>> + Send;
    fn tasks(&self, id: &str) -> impl Future<Output = Reply<Vec<Task>>> + Send;
    /// Bertanya di obrolan sampingan milik `group` dan menunggu jawabannya selesai.
    /// `fresh` dikirim bila obrolan itu harus dibuat baru, sehingga memuat riwayat grup.
    fn ask(
        &self,
        id: &str,
        group: &str,
        text: &str,
        fresh: &str,
    ) -> impl Future<Output = Reply<String>> + Send;
    /// Kejadian baru pada akun yang jendelanya terbuka dan tidak sedang dilihat.
    fn alerts(&self) -> impl Future<Output = Vec<ActivityAlert>> + Send;
    /// Membuka akun di latar belakang agar dapat dipantau, sebanyak yang muat.
    fn warm_up(&self, ids: Vec<String>) -> impl Future<Output = ()> + Send;
    /// Notifikasi Windows; mengkliknya membuka web pada `hash`.
    fn notify(&self, title: &str, body: &str, hash: &str);
    fn new_chat(&self, id: &str) -> impl Future<Output = Reply<()>> + Send;
    /// Kembali ke obrolan utama.
    fn main_chat(&self, id: &str) -> impl Future<Output = Reply<()>> + Send;
    fn show_login(&self, id: &str) -> impl Future<Output = Reply<()>> + Send;
    fn remove(&self, id: &str) -> impl Future<Output = Reply<()>> + Send;
    fn cookies(&self, id: &str) -> impl Future<Output = Reply<Vec<SavedCookie>>> + Send;
    fn set_cookies(&self, id: &str, cookies: Vec<SavedCookie>) -> impl Future<Output = Reply<()>> + Send;
}
