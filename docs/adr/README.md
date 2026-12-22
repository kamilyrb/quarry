# Mimari Karar Kayıtları (ADR)

Yeni ADR için `0000-template.md` kopyalanır, sıradaki numara verilir ve bu tablo güncellenir.

| #    | Başlık                                                                                  | Durum         | Tarih      |
|------|-----------------------------------------------------------------------------------------|---------------|------------|
| 0001 | [ADR kullanımı](0001-adr-kullanimi.md)                                                  | Kabul edildi  | 2026-10-23 |
| 0002 | [Tauri 2 + React + TypeScript](0002-tauri-react-typescript.md)                          | Kabul edildi  | 2026-10-23 |
| 0003 | [İlk hedef PostgreSQL](0003-ilk-hedef-postgresql.md)                                    | Superseded by ADR-0032 | 2026-10-23 |
| 0004 | [Ortam etiketleri ve read-only koruma](0004-ortam-etiketleri-ve-read-only-koruma.md)    | Kabul edildi  | 2026-10-23 |
| 0005 | [Material 3 tasarım dili](0005-material-3-tasarim-dili.md)                              | Kabul edildi  | 2026-10-23 |
| 0006 | [Arayüz dili İngilizce](0006-arayuz-dili-ingilizce.md)                                  | Kabul edildi  | 2026-10-23 |
| 0007 | [Bağlantı grupları](0007-baglanti-gruplari.md)                                          | Kabul edildi  | 2026-10-23 |
| 0008 | [Danger zone görsel dilinin yumuşatılması](0008-danger-zone-gorsel-dilinin-yumusatilmasi.md) | Kabul edildi  | 2026-10-23 |
| 0009 | [Frontend yığını ve uygulama iskeleti](0009-frontend-yigini.md)                         | Kabul edildi  | 2026-10-23 |
| 0010 | [SQL sınıflandırıcı (`pg_query`, fail-closed)](0010-sql-siniflandirici.md)               | Kabul edildi  | 2026-10-24 |
| 0011 | [PostgreSQL oturumu, çalıştırıcı ve keychain](0011-postgresql-oturum-ve-calistirici.md)    | Kabul edildi  | 2026-10-24 |
| 0012 | [Bağlantı ve grup dialogları](0012-baglanti-ve-grup-dialoglari.md)                        | Kabul edildi  | 2026-10-24 |
| 0013 | [SQL editörü ve sonuç grid'i](0013-sql-editoru-ve-sonuc-gridi.md)                         | Kabul edildi  | 2026-10-24 |
| 0014 | [Şema ağacı ve katalog sorguları](0014-sema-agaci.md)                                     | Kabul edildi  | 2026-10-24 |
| 0015 | [Satır limiti, "daha fazla getir" ve grid etkileşimi](0015-satir-limiti-ve-grid-etkilesimi.md) | Kabul edildi  | 2026-10-24 |
| 0016 | [Prod'da write unlock ve audit log](0016-write-unlock.md)                                  | Kabul edildi  | 2026-10-24 |
| 0017 | [Bağlantı ve grup silme](0017-baglanti-ve-grup-silme.md)                                   | Kabul edildi  | 2026-10-24 |
| 0018 | [Yerel sorgu geçmişi ve audit görüntüleyici](0018-sorgu-gecmisi-ve-audit-goruntuleyici.md)      | Kabul edildi  | 2026-10-24 |
| 0019 | [Şema ağacında arama ve sanallaştırma; tablo yapısı ve DDL](0019-sema-aramasi-ve-tablo-yapisi.md) | Kabul edildi  | 2026-10-24 |
| 0020 | [ER diyagramı](0020-er-diyagrami.md)                                                       | Kabul edildi  | 2026-10-24 |
| 0021 | [Veritabanı sağlığı (Insights, Health çekirdeği)](0021-veritabani-sagligi.md)                 | Kabul edildi  | 2026-10-24 |
| 0022 | [Kayıtlı ve parametreli sorgular](0022-kayitli-sorgular.md)                                 | Kabul edildi  | 2026-10-24 |
| 0023 | [Komut paleti (⌘K)](0023-komut-paleti.md)                                                  | Kabul edildi  | 2026-10-24 |
| 0024 | [Yazma onayında tahmini etkilenecek satır sayısı](0024-tahmini-etkilenecek-satir.md)          | Kabul edildi  | 2026-10-24 |
| 0025 | [Sonuç setini dışa aktarma (export)](0025-sonuc-export.md)                                   | Kabul edildi  | 2026-10-24 |
| 0026 | [Sonuç grid'inde düzenleme](0026-grid-duzenleme.md)                                      | Kabul edildi  | 2026-10-24 |
| 0027 | [Sonuçlarda sayfalama ve tüm satırları export](0027-sayfalama-ve-tam-export.md)              | Kabul edildi  | 2026-10-24 |
| 0028 | [SSH tüneli (grup bastion'ı)](0028-ssh-tuneli.md)                                         | Kabul edildi  | 2026-10-24 |
| 0029 | [Bağlantı başına özel CA sertifikası (TLS)](0029-ozel-ca-sertifikasi.md)                       | Kabul edildi  | 2026-10-30 |
| 0030 | [XLSX export](0030-xlsx-export.md)                                                         | Kabul edildi  | 2026-10-30 |
| 0031 | [Proje adı Quarry](0031-proje-adi-quarry.md)                                             | Kabul edildi  | 2026-12-15 |
| 0032 | [Çoklu veritabanı desteği ve driver soyutlaması](0032-coklu-veritabani.md)                 | Kabul edildi  | 2026-12-15 |
| 0033 | [Driver soyutlamasının şekli](0033-driver-soyutlamasinin-sekli.md)                         | Kabul edildi  | 2026-12-15 |
| 0034 | [Claude Code için MCP server](0034-mcp-server.md)                                          | Kabul edildi  | 2026-11-10 |
| 0035 | [Uygulama içi Ask paneli ve model sağlayıcı soyutlaması](0035-ask-paneli-ve-saglayici-soyutlamasi.md) | Kabul edildi  | 2026-12-15 |
| 0036 | [Ask panelinin varsayılan modeli makinedeki Claude Code](0036-ask-panelinde-claude-code.md) | Kabul edildi  | 2026-12-15 |
| 0037 | [macOS'ta geliştirme derlemeleri imzalanır](0037-gelistirme-derlemelerini-imzalamak.md)          | Kabul edildi  | 2026-12-21 |
| 0038 | [Bağlantının veritabanı proxy'sini uygulama başlatır](0038-uygulamanin-baslattigi-veritabani-proxyleri.md) | Kabul edildi  | 2026-12-22 |
