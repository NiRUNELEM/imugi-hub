<div align="center">
  <img src="assets/icon.png" alt="Imugi Hub" width="76" />
  <h1>Imugi Hub</h1>
  <p>ตัวจัดการแพ็กภาษา การสำรองไฟล์ และ Add-on สำหรับเกมบน Windows (x64)</p>
  <p>
    <a href="https://github.com/NiRUNELEM/imugi-hub/releases/latest">
      <img src="https://img.shields.io/github/v/release/NiRUNELEM/imugi-hub?label=Release&style=flat-square&cacheSeconds=300" alt="Latest Release" />
    </a>
  </p>
  <p>
    <a href="README.md">English</a>
    &nbsp;|&nbsp;
    <strong>ภาษาไทย</strong>
  </p>
  <p>
    <a href="https://github.com/NiRUNELEM/imugi-hub/releases/latest"><strong>ดาวน์โหลด</strong></a>
    &nbsp;&middot;&nbsp;
    <a href="https://github.com/NiRUNELEM/imugi-instances">Instances</a>
    &nbsp;&middot;&nbsp;
    <a href="https://github.com/NiRUNELEM/imugi-lang-packs">Language Packs</a>
    &nbsp;&middot;&nbsp;
    <a href="https://github.com/NiRUNELEM/imugi-addons">Add-ons</a>
    &nbsp;&middot;&nbsp;
    <a href="SECURITY.th.md">ความปลอดภัย</a>
    &nbsp;&middot;&nbsp;
    <a href="LICENSE">MIT License</a>
  </p>
</div>

---

## ระบบ Ecosystem

| Repository | หน้าที่ |
| :--- | :--- |
| [NiRUNELEM/imugi-hub](https://github.com/NiRUNELEM/imugi-hub) | ตัวแอปหลักบน Windows และ [Releases](https://github.com/NiRUNELEM/imugi-hub/releases/latest) |
| [NiRUNELEM/imugi-instances](https://github.com/NiRUNELEM/imugi-instances) | ไฟล์สูตร Instance ของแต่ละเกม เซิร์ฟเวอร์ และแคตตาล็อก |
| [NiRUNELEM/imugi-lang-packs](https://github.com/NiRUNELEM/imugi-lang-packs) | แหล่งรวมแพ็กภาษาและช่องทางอัปเดตแพ็ก |
| [NiRUNELEM/imugi-addons](https://github.com/NiRUNELEM/imugi-addons) | Add-on และตัวแพตช์เฉพาะเอนจิน ([Imugi Toolkit](https://github.com/NiRUNELEM/imugi-addons/releases/latest)) |

## ความสามารถหลัก

- **จัดการหลายเกม (Instances)**: เพิ่มและจัดการหลายเกมหรือหลายเซิร์ฟเวอร์ในหน้าต่างเดียว จากแคตตาล็อก สแกนโฟลเดอร์ หรือตั้งค่าเอง
- **สำรองและคืนค่าไฟล์เกม**: สำรองไฟล์ต้นฉบับก่อนแพตช์อัตโนมัติ สลับแพ็กได้ในคลิกเดียว เช็กโปรเซสเกมที่เปิดค้าง และแจ้งเตือนเมื่อเวอร์ชันเกมไม่ตรงกับแพ็ก
- **รองรับ Add-on แพตช์เฉพาะเอนจิน**: แยกตัวแพตช์แต่ละเอนจินออกเป็น Add-on ทำงานผ่านโฟลเดอร์พักไฟล์ก่อนเขียนลงตัวเกมจริง เพื่อให้สำรองและคืนค่าได้ปลอดภัย
- **นำเข้าแพ็กและเพิ่มแหล่งออนไลน์**: นำเข้าไฟล์ `.imugi.zip`, `.zip`, `.json` จากเครื่อง หรือเพิ่ม URL ของ `registry.json` เพื่อรับอัปเดตแพ็ก
- **อัปเดตแอปในตัว**: เช็กอัปเดตและตรวจความถูกต้องของไฟล์ก่อนติดตั้ง รองรับทั้งเวอร์ชัน `Stable` และ `Alpha`
- **ภาษาของแอป**: ภาษาไทย (`th`) และภาษาอังกฤษ (`en-US`)

### Add-on เสริม ([Imugi Toolkit](https://github.com/NiRUNELEM/imugi-addons/releases/latest))

ติดตั้งอัตโนมัติเมื่อจำเป็น หรือจัดการเองได้ที่ **Add-on Manager** ดูรายการเครื่องมือและบันทึกสถาปัตยกรรมได้ที่ [Imugi Add-ons](https://github.com/NiRUNELEM/imugi-addons) และ [Architecture Notes](https://github.com/NiRUNELEM/imugi-addons/blob/alpha/docs/ARCHITECTURE.th.md)

## เริ่มต้นใช้งาน

1. ดาวน์โหลดไฟล์ `.exe` และ `SHA256SUMS.txt` จากหน้า [Releases](https://github.com/NiRUNELEM/imugi-hub/releases/latest)
2. ตรวจสอบแฮชของไฟล์:
   ```powershell
   Get-FileHash .\imugi-hub-v*-windows-x64.exe -Algorithm SHA256
   ```
3. เปิดไฟล์ `.exe` โดยไม่ต้องติดตั้ง เพิ่มหรือสแกน Instance เกม เลือกแพ็กภาษา แล้วกดติดตั้งแพตช์

ข้อมูลแอปเก็บที่ `%APPDATA%\ImugiHub` โดยค่าเริ่มต้น และสามารถย้ายโฟลเดอร์เก็บข้อมูลได้ใน **ตั้งค่า > พื้นที่จัดเก็บ (Settings > Storage)**

## คอมไพล์จากซอร์สโค้ด

ต้องใช้ Rust 1.80+ (`x86_64-pc-windows-msvc`): รัน `cargo test` และ `cargo build --release` จะได้ไฟล์ `target\release\imugi-hub.exe`

## หมายเหตุ

โปรเจกต์นี้ตั้งใจทำขึ้นเพื่อใช้งานเอง โดยโฟกัสเฉพาะระบบภาษาเพื่อแตะต้องไฟล์เกมให้น้อยที่สุดและย้อนคืนค่าได้เสมอ ขณะเดียวกันก็เปิดทางให้รองรับ Add-on เสริมได้อย่างปลอดภัย โปรเจกต์นี้ยังเป็นพื้นที่ฝึกฝนจริงด้านการออกแบบสถาปัตยกรรมซอฟต์แวร์ โครงสร้าง ecosystem ความปลอดภัยของระบบและการแยกสิทธิ์บน Windows การปรับจูนประสิทธิภาพ ไปจนถึงการออกแบบ UX/UI เดสก์ท็อปและหน้าจอ Rust GPU อย่างต่อเนื่องด้วยครับ

## ข้อสงวนสิทธิ์

Imugi Hub ทำงานเฉพาะกับตัวเกมแท้ที่ติดตั้งไว้บนเครื่องของผู้ใช้แล้วเท่านั้น รีโพนี้ไม่แจกไฟล์รันเกม ไฟล์เกมต้นฉบับ คีย์ถอดรหัส หรือ DLL ฉีดโค้ด ชื่อเกม เครื่องหมายการค้า และภาพประกอบทั้งหมดเป็นลิขสิทธิ์ของเจ้าของสิทธิ์นั้นๆ

## ความปลอดภัย

ดูรายละเอียดเวอร์ชันที่รองรับ การตรวจลายเซ็น Ed25519 ระบบป้องกัน SSRF/พาธ/ไฟล์สำรอง ขอบเขตความไว้วางใจ และช่องทางแจ้งช่องโหว่ได้ที่ [SECURITY.th.md](SECURITY.th.md) ([English Security Policy](SECURITY.md))

## ใบอนุญาต

[MIT](LICENSE)
