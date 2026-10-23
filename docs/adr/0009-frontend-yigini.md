# ADR-0009: Frontend yığını ve uygulama iskeleti

- **Durum:** Kabul edildi
- **Tarih:** 2026-10-23
- **Karar verenler:** Kamil

## Bağlam

ADR-0005 bileşen kütüphanesi seçimini açık bırakmıştı. İskelet kurulurken state, font ve backend erişimi için de karar gerekti.

## Karar

- **Bileşen kütüphanesi yok (MUI kullanılmıyor).** Material 3 token'ları ve sınıfları `src/styles/app.css` içinde,
  mockup'tan port edildi. Sebep: ortam renkleri ve danger zone, MUI teması ile sürekli çatışırdı; ayrıca paket ağır.
  Erişilebilirlik gerektiren karmaşık parçalarda (menü, dialog) ileride Radix gibi stilsiz bir kütüphane eklenebilir.
- **State:** `zustand` (`src/state/store.ts`). Küçük, boilerplate yok.
- **Font ve ikonlar lokal:** `@fontsource-variable/roboto-flex`, `@fontsource/jetbrains-mono`, `material-symbols`.
  CSP ağ erişimine izin vermiyor (`tauri.conf.json`), uygulama offline çalışır.
- **Backend erişimi:** `src/api/` arkasında tek `Api` arayüzü. Tauri içinde `invoke`, tarayıcıda in-memory mock.
  `npm run dev` ile UI tarayıcıda önizlenebilir (ADR-0002).
- **Testler:** frontend `vitest`, backend `cargo test`. Güvenlik kuralları (`src/safety/`, `domain.rs`) testsiz değiştirilmez.
- **Rust tarafı:** `domain.rs` (model), `workspace.rs` (JSON kalıcılık, atomik yazma, grup döngüsü doğrulama),
  `commands.rs` (Tauri command'ları), `error.rs` (`{ code, message }` hata formatı).

## Sonuçlar

- Olumlu: Mockup ile birebir görsel tutarlılık; hafif paket; tarayıcıda hızlı geliştirme.
- Olumsuz: Dialog, menü, focus yönetimi gibi bileşenleri kendimiz yazacağız.
- Takip: `app.css` büyüdükçe bileşen bazlı dosyalara bölünmeli.
