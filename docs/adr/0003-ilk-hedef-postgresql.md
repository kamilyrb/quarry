# ADR-0003: İlk desteklenen veritabanı PostgreSQL

- **Durum:** Superseded by ADR-0032
- **Tarih:** 2026-10-23
- **Karar verenler:** Kamil

## Bağlam

Birden fazla DB'yi aynı anda desteklemek, metadata sorguları, tip sistemleri ve dialect farkları yüzünden MVP'yi yavaşlatır.

## Karar

MVP yalnızca PostgreSQL'i destekler. Ancak backend'de bir `Driver` trait'i (bağlan, metadata oku, sorgu çalıştır,
statement sınıflandır) tanımlanır, böylece MySQL / SQLite sonradan eklenebilir.
SQL ayrıştırma için PostgreSQL'in kendi parser'ını kullanan `pg_query` (libpg_query) tercih edilir; olmazsa `sqlparser-rs`.

## Sonuçlar

- Olumlu: Odaklı MVP; PostgreSQL'in `READ ONLY` transaction desteği güvenlik katmanı için iyi bir temel.
- Olumsuz: Erken soyutlama riski; `Driver` trait'i ikinci DB eklenene kadar minimal tutulmalı.
