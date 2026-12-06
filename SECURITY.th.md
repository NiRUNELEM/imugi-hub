# นโยบายความปลอดภัย (Security Policy)

[English](SECURITY.md) | **ภาษาไทย**

## เวอร์ชันที่รองรับ

| เวอร์ชัน | สถานะการรองรับ | หมายเหตุ |
| :--- | :--- | :--- |
| `v1.1.x` (`v1.1.2+`) | รองรับ | รุ่น Stable ปัจจุบัน (Windows x64) |
| `v1.0.x` / `alpha` รุ่นเก่า | ไม่รองรับ | โปรดอัปเดตเป็นรุ่น `v1.1.x` ล่าสุด |

## สถาปัตยกรรมความปลอดภัยที่ตรวจสอบแล้ว (`v1.1.2`)

Imugi Hub บังคับใช้มาตรการป้องกันหลายชั้นทั้งระบบอัปเดต เครือข่าย การแตกไฟล์ การสำรอง/คืนค่า และการทำงานของ Add-on:

- **ระบบอัปเดตแอปพร้อมลายเซ็นออฟไลน์ Ed25519 (`updater_service.rs`, `security.rs`):**
  - ตรวจสอบลายเซ็น Ed25519 แบบเข้มงวด (`verify_ed25519_release_sig` ผ่าน `ed25519_dalek::VerifyingKey::verify_strict`) ผูกกับ `imugi-hub-release-v1`, เวอร์ชัน และ SHA-256 64-hex (`canonical_release_message`)
  - ตรึงแหล่งดาวน์โหลดไว้เฉพาะ GitHub Releases ทางการ (`api.github.com`, `github.com/NiRUNELEM/imugi-hub/releases/download/`, `objects.githubusercontent.com`, `release-assets.githubusercontent.com`) ปฏิเสธการดาวน์เกรด ตรวจโครงสร้าง PE32+ x64 Windows GUI (`validate_pe_x64_gui_exe`) และสลับไฟล์ผ่านสคริปต์กัน TOCTOU (`apply_update.ps1`) ที่รับค่าผ่าน environment variables, ตรวจ SHA-256 ซ้ำก่อน `Move-Item` และสำรอง `.bak` สำหรับกู้คืน
- **HTTPS-Only, ป้องกัน SSRF และกั้นพาธอันตราย (`security.rs`, `instance.rs`):**
  - ดาวน์โหลดระยะไกลผ่าน `%SystemRoot%\System32\curl.exe` ด้วย `--proto =https`, TLS 1.2+, ตรวจทุก redirect hop ทีละขั้น (สูงสุด 5 hops) และจำกัดขนาด (`2 MB` metadata, `150 MB` แพ็กภาษา, `250 MB` ตัวอัปเดตแอป)
  - `validate_https_url` และ `enforce_origin_isolation` บล็อก `http://`, การสลับต้นทางจาก `https://` ไป `file://`, backslash, อักขระควบคุม, ช่องว่าง, userinfo (`@`), ไอพีส่วนตัว/loopback/link-local/CGNAT (รวม IPv4-mapped IPv6 และรูปย่อ hex/octal/decimal) รวมถึงผล DNS ที่ชี้ไปยังไอพีภายใน
  - `is_unc_or_device_path` และ `is_blocked_storage_path` บล็อกพาธ UNC/อุปกรณ์แบบผสม slash (`\\host\share`, `/\`, `\/`, `/?/unc/`, `\\.\`, `/??/`) และโฟลเดอร์ระบบ Windows (`\Windows`, `\System32`, `\SysWOW64`, `\Program Files`, `\ProgramData`)
- **การป้องกันไฟล์ซิปและ Override (`security.rs`, `override_service.rs`, `addon_service.rs`):**
  - `safe_unzip_allowlisted` (`2,000` รายการ / `1 GiB`), `safe_unzip_addon_bundle` (`500` รายการ / `128 MiB`, อนุญาต `.exe` เฉพาะชั้นแรกใน `bin/`) และ `safe_unzip_app_release` (`50` รายการ / `128 MiB`) ปฏิเสธ `..`, `:`, และ `/` หรือ `\` นำหน้า
  - โหมด `override` (`collect_override_files`, `is_allowed_pack_ext`) บล็อก `.exe`, `.dll`, `.ps1`, `.bat`, สคริปต์ และ symlink/junction ก่อนแตะโฟลเดอร์ปลายทาง
- **ความสมบูรณ์ของไฟล์สำรอง การคืนค่า และตัวตรวจ Launcher (`backup_service.rs`, `launcher_service.rs`):**
  - สำรองไฟล์ต้นฉบับแบบ content-addressed SHA-256 (`backup/blobs/<sha256>`) และตรวจแฮชซ้ำทั้งก่อนและหลังการแทนที่ไฟล์
  - ปฏิเสธการทำงานทันทีหาก `backup_manifest.json` เสียหาย ตรวจจับสถานะแพตช์ค้าง (`commit_started` / `patched_sha256`) บล็อกการคืนค่าข้ามเวอร์ชันเกมหากไม่ได้ยืนยัน เช็กโปรเซสเกม/launcher ที่เปิดอยู่ และปฏิเสธ symlink หรือ NTFS reparse point (`reject_symlink_or_reparse_in_tree`)
  - `validate_launcher_exe` บล็อกพาธ UNC/device ไฟล์ที่ไม่ใช่ `.exe` โฟลเดอร์ระบบ Windows และไบนารี LOLBins (`cmd`, `powershell`, `pwsh`, `mshta`, `rundll32`, `regsvr32`, `msiexec`, `certutil` ฯลฯ)
- **วงจรชีวิต Add-on และเกตความเข้ากันได้ (`addon_service.rs`, `package_store.rs`, `external_channel.rs`):**
  - ตัวทำงาน Add-on ที่ผ่านการตรวจ `validate_launcher_exe` + `exe_sha256` จะรันแบบซ่อนหน้าต่างคอนโซล (`CREATE_NO_WINDOW`) และผูกกับ Win32 Job Object (`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`) เพื่อปิดโปรเซสลูกทันทีเมื่อปิดแอปหลัก
  - คำสั่ง `build-patch` เขียนไฟล์ลงโฟลเดอร์พัก `.patch_staging_<ts>` เท่านั้น ก่อนให้ Hub ตรวจนามสกุลไฟล์และสำรองต้นฉบับ
  - รองรับเกต `min_hub_version` และ `required_features` (`v2_manifest`, `override_dir`, `addon_v1`, `thai_shaper_v2`) ผ่าน `check_hub_compatibility`

## ขอบเขตที่ไม่ครอบคลุมและความไว้วางใจ

- **แพลตฟอร์ม:** ออกแบบสำหรับ Windows x64 (`curl.exe` และ Windows PowerShell) เท่านั้น
- **ขอบเขตเฉพาะระบบภาษา:** ไม่ใช้การฉีด `.dll`/HybridCLR ไม่ใช้ kernel driver ไม่แก้ไข Windows Registry เพื่อแพตช์เกม และไม่แก้ไขโฟลเดอร์เกมจริงระหว่างดึงข้อความหรือ QA
- **Add-on และแหล่งข้อมูลภายนอก:** Add-on ตรวจ `bundle_sha256` และ `exe_sha256` (รวมถึงลายเซ็น Ed25519 `.sig` เมื่อมี `bundle_sig_url`) ส่วนบันเดิลที่ไม่มี `bundle_sig_url` อาศัยการส่งผ่าน GitHub HTTPS ร่วมกับค่าตรวจ `SHA256SUMS.txt` และเมื่อรันตัวทำงาน Add-on จะใช้สิทธิ์บัญชีผู้ใช้ Windows ปัจจุบัน ดังนั้นควรติดตั้ง Add-on และเพิ่ม URL แหล่งข้อมูลจากผู้ดูแลที่ไว้ใจได้เท่านั้น

## การแจ้งช่องโหว่ด้านความปลอดภัย

- **แจ้งช่องโหว่แบบส่วนตัว (แนะนำ):** เปิดรายงานผ่าน GitHub Security Advisory ที่ [https://github.com/NiRUNELEM/imugi-hub/security/advisories/new](https://github.com/NiRUNELEM/imugi-hub/security/advisories/new)
- **บั๊กทั่วไปที่ไม่เป็นความลับ:** เปิด Issue ได้ที่ [https://github.com/NiRUNELEM/imugi-hub/issues](https://github.com/NiRUNELEM/imugi-hub/issues)

โปรดระบุขั้นตอนการทำซ้ำ เวอร์ชันที่ใช้งาน และบันทึกการวินิจฉัยที่เกี่ยวข้อง ห้ามอัปโหลดไฟล์ตัวเกม ไฟล์ข้อมูลเกม คีย์ถอดรหัส หรือ `.release-keys/`
