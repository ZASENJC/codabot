use super::{Navigation, activate, splash::Splash};
use crate::navigation::PagePhase;
use tauri::{
    AppHandle, Manager,
    menu::{AboutMetadata, Menu, MenuItem, PredefinedMenuItem, Submenu, WINDOW_SUBMENU_ID},
};

const MENU_SETTINGS: &str = "menu:settings";
const MENU_NEW_CODA: &str = "menu:newCoda";
const MENU_RELOAD: &str = "menu:reload";
const MENU_QUIT: &str = "menu:quit";

// macOS 原生選單列與系統快速鍵：編輯與視窗類由系統原生角色提供，設定（⌘,）、新建 Coda（⌘N）、重新載入（⌘R）與退出（⌘Q）由宿主接管。
pub fn install(app: &AppHandle) -> tauri::Result<()> {
    let pkg = app.package_info();
    let appName = crate::native::currentAppName();
    let about = AboutMetadata {
        name: Some(appName.into()),
        version: Some(pkg.version.to_string()),
        ..Default::default()
    };

    let app_menu = Submenu::with_items(
        app,
        appName,
        true,
        &[
            &PredefinedMenuItem::about(app, Some(&format!("关于 {appName}")), Some(about))?,
            &PredefinedMenuItem::separator(app)?,
            &MenuItem::with_id(app, MENU_SETTINGS, "设置…", true, Some("CmdOrCtrl+,"))?,
            &PredefinedMenuItem::separator(app)?,
            &PredefinedMenuItem::services(app, Some("服务"))?,
            &PredefinedMenuItem::separator(app)?,
            &PredefinedMenuItem::hide(app, Some(&format!("隐藏 {appName}")))?,
            &PredefinedMenuItem::hide_others(app, Some("隐藏其他"))?,
            &PredefinedMenuItem::show_all(app, Some("全部显示"))?,
            &PredefinedMenuItem::separator(app)?,
            &MenuItem::with_id(
                app,
                MENU_QUIT,
                format!("退出 {appName}"),
                true,
                Some("CmdOrCtrl+Q"),
            )?,
        ],
    )?;

    let is_bot = crate::native::currentAppProduct() == "bot";
    let close_window = PredefinedMenuItem::close_window(app, Some("关闭窗口"))?;
    let file_menu = if is_bot {
        let new_coda = MenuItem::with_id(app, MENU_NEW_CODA, "新建 Coda", true, Some("CmdOrCtrl+N"))?;
        let sep = PredefinedMenuItem::separator(app)?;
        Submenu::with_items(app, "文件", true, &[&new_coda, &sep, &close_window])?
    } else {
        Submenu::with_items(app, "文件", true, &[&close_window])?
    };

    let edit_menu = Submenu::with_items(
        app,
        "编辑",
        true,
        &[
            &PredefinedMenuItem::undo(app, Some("撤销"))?,
            &PredefinedMenuItem::redo(app, Some("重做"))?,
            &PredefinedMenuItem::separator(app)?,
            &PredefinedMenuItem::cut(app, Some("剪切"))?,
            &PredefinedMenuItem::copy(app, Some("复制"))?,
            &PredefinedMenuItem::paste(app, Some("粘贴"))?,
            &PredefinedMenuItem::select_all(app, Some("全选"))?,
        ],
    )?;

    let view_menu = Submenu::with_items(
        app,
        "显示",
        true,
        &[
            &MenuItem::with_id(app, MENU_RELOAD, "重新载入", true, Some("CmdOrCtrl+R"))?,
            &PredefinedMenuItem::separator(app)?,
            &PredefinedMenuItem::fullscreen(app, Some("切换全屏"))?,
        ],
    )?;

    let window_menu = Submenu::with_id_and_items(
        app,
        WINDOW_SUBMENU_ID,
        "窗口",
        true,
        &[
            &PredefinedMenuItem::minimize(app, Some("最小化"))?,
            &PredefinedMenuItem::maximize(app, Some("缩放"))?,
            &PredefinedMenuItem::separator(app)?,
            &PredefinedMenuItem::bring_all_to_front(app, Some("前置全部窗口"))?,
        ],
    )?;

    let menu = Menu::with_items(
        app,
        &[&app_menu, &file_menu, &edit_menu, &view_menu, &window_menu],
    )?;
    app.set_menu(menu)?;

    app.on_menu_event(move |app, event| match event.id().as_ref() {
        MENU_QUIT => app.exit(0),
        MENU_SETTINGS => dispatch_page_command(app, "settings"),
        MENU_NEW_CODA if is_bot => dispatch_page_command(app, "newCoda"),
        MENU_RELOAD => reload_main_page(app),
        _ => (),
    });
    Ok(())
}

fn dispatch_page_command(app: &AppHandle, command: &str) {
    if app.state::<Splash>().is_holding_window() {
        return;
    }
    let navigation = app.state::<Navigation>();
    let port = navigation.port();
    if port == 0 || !matches!(navigation.policy.phase(), PagePhase::Ready { .. }) {
        return;
    }
    if let Some(main) = app.get_webview_window("main") {
        activate(app);
        let origin = format!("http://127.0.0.1:{port}");
        let _ = main.eval(format!(
            "(()=>{{const q=new URLSearchParams(location.search);if(location.origin!=='{origin}'||location.pathname!=='/'||q.get('desktop')!=='1')return;window.dispatchEvent(new CustomEvent('coda:menu-command',{{detail:'{command}'}}));}})();"
        ));
    }
}

fn reload_main_page(app: &AppHandle) {
    if app.state::<Splash>().is_holding_window() {
        return;
    }
    let port = app.state::<Navigation>().port();
    if port == 0 {
        return;
    }
    if let Some(main) = app.get_webview_window("main") {
        activate(app);
        let origin = format!("http://127.0.0.1:{port}");
        let _ = main.eval(format!(
            "(()=>{{const q=new URLSearchParams(location.search);if(location.origin!=='{origin}'||location.pathname!=='/'||q.get('desktop')!=='1')return;location.reload();}})();"
        ));
    }
}
