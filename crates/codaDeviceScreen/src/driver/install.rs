//! 驱动与证书的安装、更新和卸载。由宿主发起，在带管理员权限的短命子进程中执行。
use super::{client, wire};
use crate::{driverArg, protocol::DriverStatus};
use std::{io::Write, path::PathBuf};
use windows::{
    Win32::{
        Devices::{DeviceAndDriverInstallation::*, Properties::{DEVPKEY_Device_DriverInfPath, DEVPROPTYPE}},
        Foundation::*,
        Security::Cryptography::*,
        System::{
            Com::{COINIT_APARTMENTTHREADED, CoInitializeEx},
            Threading::{GetExitCodeProcess, INFINITE, WaitForSingleObject},
        },
        UI::{
            Shell::{SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW},
            WindowsAndMessaging::SW_HIDE,
        },
    },
    core::{BOOL, Error, GUID, HSTRING, PCWSTR, Result, w},
};

const hardwareId: &str = "Root\\CodaDeviceScreen";
const certificateName: PCWSTR = w!("Coda Device Screen Driver");
const displayClass: GUID = GUID::from_u128(0x4d36e968_e325_11ce_bfc1_08002be10318);

/// 随应用附带的驱动包。
struct Package {
    /// 文件名与内容，安装信息在最前
    files: &'static [(&'static str, &'static [u8])],
    certificate: &'static [u8],
}

#[cfg(driverPackage)]
const package: Option<Package> = Some(Package {
    files: &[
        ("codaDeviceScreen.inf", include_bytes!("../../driver/package/codaDeviceScreen.inf")),
        ("codaDeviceScreen.dll", include_bytes!("../../driver/package/codaDeviceScreen.dll")),
        ("codaDeviceScreen.cat", include_bytes!("../../driver/package/codaDeviceScreen.cat")),
    ],
    certificate: include_bytes!("../../driver/package/codaDeviceScreen.cer"),
});
#[cfg(not(driverPackage))]
const package: Option<Package> = None;

pub fn status() -> DriverStatus {
    match (client::version(), package) {
        (Some(wire::version), _) => DriverStatus::Ready,
        (_, None) => DriverStatus::Unavailable,
        (Some(_), _) => DriverStatus::Outdated,
        (None, _) => DriverStatus::Missing,
    }
}

/// 请求管理员授权后安装或卸载，等待完成。
pub fn change(install: bool) -> std::result::Result<(), String> {
    // 外壳接口要求单线程套间，不改动调用方线程。
    let run = move || {
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        elevate(install)
    };
    std::thread::spawn(run).join().unwrap_or_else(|_| Err("驱动操作意外中断".into()))
}

fn elevate(install: bool) -> std::result::Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| format!("无法定位自身程序：{e}"))?;
    let file = HSTRING::from(exe.as_os_str());
    let parameters = HSTRING::from(format!("{driverArg} {}", if install { "install" } else { "remove" }));
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS,
        lpVerb: w!("runas"),
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: PCWSTR(parameters.as_ptr()),
        nShow: SW_HIDE.0,
        ..Default::default()
    };
    let mut run = || unsafe {
        ShellExecuteExW(&mut info)?;
        let process = windows::core::Owned::new(info.hProcess);
        WaitForSingleObject(*process, INFINITE);
        let mut code = 0;
        GetExitCodeProcess(*process, &mut code)?;
        Ok(code)
    };
    let code = run().map_err(|error: Error| {
        if error.code() == ERROR_CANCELLED.to_hresult() {
            "没有获得管理员授权".to_owned()
        } else {
            format!("无法请求管理员授权：{}", error.message())
        }
    })?;
    match WIN32_ERROR(code) {
        ERROR_SUCCESS => Ok(()),
        ERROR_SUCCESS_REBOOT_REQUIRED => Err("需要重启电脑才能完成".into()),
        error => {
            let action = if install { "安装" } else { "卸载" };
            Err(format!("驱动{action}失败：{}", Error::from(error).message()))
        }
    }
}

/// 短命子进程入口，以系统错误码作为退出码。安装和卸载须有管理员权限。
/// `status` 供卸载程序查询，驱动已安装时返回 0。
pub fn runHelper(action: &str) -> i32 {
    let result = match action {
        "status" => client::version().map(|_| false).ok_or(ERROR_FILE_NOT_FOUND.into()),
        "install" => install(),
        "remove" => remove(),
        _ => Err(ERROR_INVALID_PARAMETER.into()),
    };
    match result {
        Ok(false) => ERROR_SUCCESS.0 as i32,
        Ok(true) => ERROR_SUCCESS_REBOOT_REQUIRED.0 as i32,
        Err(error) => {
            // 系统错误码并入 HRESULT 时占低 16 位，其余原样返回。
            let code = error.code().0;
            if code as u32 >> 16 == 0x8007 { code & 0xffff } else { code }
        }
    }
}

/// 返回是否需要重启。更新时先移除旧版本，避免残留多份。
fn install() -> Result<bool> {
    let Package { files, certificate } = package.ok_or(ERROR_FILE_NOT_FOUND)?;
    let mut reboot = remove()?;
    // 文件即使被改动，也过不了系统对目录文件的签名校验。
    let directory = PathBuf::from(std::env::var_os("SystemRoot").ok_or(ERROR_PATH_NOT_FOUND)?)
        .join(format!("Temp\\codaDeviceScreen-{:032x}", GUID::new()?.to_u128()));
    let run = || -> Result<bool> {
        // 普通用户也能在系统临时目录中建文件，已存在的一律不用。
        std::fs::create_dir(&directory)?;
        for (name, data) in files {
            std::fs::File::create_new(directory.join(name))?.write_all(data)?;
        }
        for store in [w!("ROOT"), w!("TrustedPublisher")] {
            unsafe {
                CertAddEncodedCertificateToStore(
                    Some(openStore(store)?.0),
                    X509_ASN_ENCODING,
                    certificate,
                    CERT_STORE_ADD_REPLACE_EXISTING,
                    None,
                )?;
            }
        }
        createDevice()?;
        let inf = HSTRING::from(directory.join(files[0].0).as_os_str());
        let mut reboot = BOOL(0);
        unsafe {
            UpdateDriverForPlugAndPlayDevicesW(
                None,
                &HSTRING::from(hardwareId),
                &inf,
                INSTALLFLAG_FORCE,
                Some(&mut reboot),
            )?;
        }
        Ok(reboot.as_bool())
    };
    let result = run();
    let _ = std::fs::remove_dir_all(&directory);
    match result {
        Ok(again) => reboot |= again,
        Err(error) => {
            // 不留下没有驱动的设备和多余的证书。
            let _ = remove();
            return Err(error);
        }
    }
    Ok(reboot)
}

/// 移除设备、驱动包和证书，返回是否需要重启。没有安装时什么也不做。
fn remove() -> Result<bool> {
    let reboot = removeDevices();
    // 驱动没有移除干净时，也不留下受信任的证书。
    removeCertificates()?;
    reboot
}

fn removeDevices() -> Result<bool> {
    let mut reboot = false;
    let devices = Devices::all()?;
    for data in devices.ours() {
        let inf = devices.infName(&data);
        let mut again = BOOL(0);
        unsafe { DiUninstallDevice(HWND::default(), devices.0, &data, Default::default(), Some(&mut again))? };
        reboot |= again.as_bool();
        if let Some(inf) = inf {
            unsafe { SetupUninstallOEMInfW(&inf, SUOI_FORCEDELETE, None).ok()? };
        }
    }
    Ok(reboot)
}

fn removeCertificates() -> Result<()> {
    for name in [w!("ROOT"), w!("TrustedPublisher")] {
        let store = openStore(name)?;
        // SAFETY: 删除会释放传入的证书上下文，每次重新查找。
        unsafe {
            loop {
                let found = CertFindCertificateInStore(
                    store.0,
                    X509_ASN_ENCODING,
                    0,
                    CERT_FIND_SUBJECT_STR_W,
                    Some(certificateName.as_ptr().cast()),
                    None,
                );
                if found.is_null() {
                    break;
                }
                CertDeleteCertificateFromStore(found)?;
            }
        }
    }
    Ok(())
}

struct Store(HCERTSTORE);

impl Drop for Store {
    fn drop(&mut self) {
        let _ = unsafe { CertCloseStore(Some(self.0), 0) };
    }
}

fn openStore(name: PCWSTR) -> Result<Store> {
    unsafe {
        CertOpenStore(
            CERT_STORE_PROV_SYSTEM_W,
            CERT_QUERY_ENCODING_TYPE(0),
            None,
            CERT_OPEN_STORE_FLAGS(CERT_SYSTEM_STORE_LOCAL_MACHINE),
            Some(name.as_ptr().cast()),
        )
        .map(Store)
    }
}

/// 建立由本驱动管理的设备节点。
fn createDevice() -> Result<()> {
    unsafe {
        let devices = Devices(SetupDiCreateDeviceInfoList(Some(&displayClass), None)?);
        let mut data = deviceData();
        SetupDiCreateDeviceInfoW(
            devices.0,
            w!("Display"),
            &displayClass,
            None,
            None,
            DICD_GENERATE_ID,
            Some(&mut data),
        )?;
        // 多字符串，以两个 0 结尾。
        let ids: Vec<u8> = hardwareId.encode_utf16().chain([0, 0]).flat_map(u16::to_le_bytes).collect();
        SetupDiSetDeviceRegistryPropertyW(devices.0, &mut data, SPDRP_HARDWAREID, Some(&ids))?;
        SetupDiCallClassInstaller(DIF_REGISTERDEVICE, devices.0, Some(&data))
    }
}

struct Devices(HDEVINFO);

impl Drop for Devices {
    fn drop(&mut self) {
        let _ = unsafe { SetupDiDestroyDeviceInfoList(self.0) };
    }
}

fn deviceData() -> SP_DEVINFO_DATA {
    SP_DEVINFO_DATA { cbSize: size_of::<SP_DEVINFO_DATA>() as u32, ..Default::default() }
}

impl Devices {
    fn all() -> Result<Self> {
        let flags = SETUP_DI_GET_CLASS_DEVS_FLAGS(0);
        unsafe { SetupDiGetClassDevsW(Some(&displayClass), None, None, flags).map(Self) }
    }

    fn ours(&self) -> Vec<SP_DEVINFO_DATA> {
        (0..)
            .map_while(|index| {
                let mut data = deviceData();
                unsafe { SetupDiEnumDeviceInfo(self.0, index, &mut data) }.ok().map(|()| data)
            })
            .filter(|data| {
                let mut ids = [0u8; 512];
                let read = unsafe {
                    SetupDiGetDeviceRegistryPropertyW(self.0, data, SPDRP_HARDWAREID, None, Some(&mut ids), None)
                };
                read.is_ok() && text(&ids).eq_ignore_ascii_case(hardwareId)
            })
            .collect()
    }

    /// 系统收录驱动包时分配的文件名，如 `oem12.inf`。
    fn infName(&self, data: &SP_DEVINFO_DATA) -> Option<HSTRING> {
        let mut kind = DEVPROPTYPE::default();
        let mut name = [0u8; 256];
        unsafe {
            SetupDiGetDevicePropertyW(
                self.0,
                data,
                &DEVPKEY_Device_DriverInfPath,
                &mut kind,
                Some(&mut name),
                None,
                0,
            )
            .ok()?;
        }
        Some(HSTRING::from(text(&name)))
    }
}

/// 缓冲中第一个以 0 结尾的字符串。
fn text(bytes: &[u8]) -> String {
    let (pairs, _) = bytes.as_chunks();
    let units: Vec<u16> = pairs.iter().map(|&pair| u16::from_le_bytes(pair)).take_while(|&unit| unit != 0).collect();
    String::from_utf16_lossy(&units)
}
