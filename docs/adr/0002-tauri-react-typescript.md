# ADR-0002: Uygulama çatısı olarak Tauri 2 + React + TypeScript

- **Durum:** Kabul edildi
- **Tarih:** 2026-10-23
- **Karar verenler:** Kamil

## Bağlam

Uygulama macOS, Windows ve Linux'ta çalışan bir masaüstü uygulaması olmalı. Büyük sonuç setlerini akıcı göstermeli,
hafif olmalı ve DB bağlantısı/şifre yönetimi gibi hassas işleri güvenli bir katmanda yapmalı.

## Karar

- **Tauri 2**: Native pencere ve sistem WebView'i; backend Rust.
- **Rust backend**: Bağlantılar, sorgu çalıştırma, SQL sınıflandırma (read-only koruması) ve keychain erişimi.
  Frontend hiçbir zaman doğrudan DB'ye bağlanmaz, sadece Tauri command'ları çağırır.
- **React + TypeScript + Vite** frontend. Backend çağrıları ince bir `api` katmanı arkasında tutulur; böylece frontend
  tarayıcıda mock backend ile de çalışır (hızlı UI geliştirme ve önizleme için).

## Değerlendirilen alternatifler

- **Electron + Node:** Olgun ekosistem, ama ~150MB+ paket ve yüksek RAM; DB sürücüleri JS'te.
- **Kotlin + Compose Desktop / JavaFX:** DataGrip'e en yakın yığın (JVM), ama modern UI geliştirme hızı düşük.
- **Qt (C++):** Performanslı, ama geliştirme maliyeti yüksek.

## Sonuçlar

- Olumlu: Küçük paket boyutu, güvenlik kritik kod Rust'ta, tip güvenliği her iki tarafta.
- Olumsuz: Platformlar arasında WebView farkları (WebKit / WebView2 / WebKitGTK) test edilmeli.
- Takip: Geliştirme makinesine Rust toolchain kurulmalı (`rustup`); şu an kurulu değil.
