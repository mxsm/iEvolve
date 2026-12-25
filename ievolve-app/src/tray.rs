//! Left click shows the reusable panel. Right click opens the native menu.

use tauri::{
    AppHandle, Manager, PhysicalPosition, PhysicalSize,
    menu::{Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
};

use crate::{
    main_window::TRAY,
    startup::{self, Step},
};

pub fn create(app: &AppHandle) -> tauri::Result<()> {
    let open = MenuItem::with_id(app, "open", "打开主窗口", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "退出", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&open, &quit])?;
    let mut tray = TrayIconBuilder::new()
        .tooltip("iEvolve")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "open" => startup::advance(app, Step::Reopen),
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                position,
                ..
            } = event
            {
                let _ = open_panel(tray.app_handle(), position);
            }
        });
    if let Some(icon) = app.default_window_icon() {
        tray = tray.icon(icon.clone());
    }
    tray.build(app)?;
    Ok(())
}

fn open_panel(app: &AppHandle, click: PhysicalPosition<f64>) -> tauri::Result<()> {
    let panel = app
        .get_webview_window(TRAY)
        .ok_or(tauri::Error::WindowNotFound)?;
    let monitor = match panel.monitor_from_point(click.x, click.y)? {
        Some(monitor) => monitor,
        None => panel
            .primary_monitor()?
            .ok_or(tauri::Error::WindowNotFound)?,
    };
    let area = monitor.work_area();
    let (position, size) = placement(click, area.position, area.size, monitor.scale_factor());
    // Change monitors first, then use the destination DPI for the actual size.
    panel.set_position(position)?;
    panel.set_size(size)?;
    panel.show()?;
    panel.set_focus()
}

/// All geometry is in physical pixels. Clamp the panel itself on a short work
/// area, preserving scroll access instead of pushing controls below the taskbar.
fn placement(
    click: PhysicalPosition<f64>,
    origin: PhysicalPosition<i32>,
    area: PhysicalSize<u32>,
    scale: f64,
) -> (PhysicalPosition<i32>, PhysicalSize<u32>) {
    // Include the non-client resize margins Windows can add even without decorations.
    let gap = (18.0 * scale).round() as u32;
    let axis = |start: i32, length: u32, logical: f64, point: f64, center: bool| {
        let inset = gap.min(length / 4);
        let size = ((logical * scale).round() as u32).min(length - 2 * inset);
        let offset = if center { size / 2 } else { size + inset };
        let min = i64::from(start) + i64::from(inset);
        let max = i64::from(start) + i64::from(length - size - inset);
        let position = (i64::from(point.round() as i32) - i64::from(offset)).clamp(min, max);
        (position as i32, size)
    };
    let (x, width) = axis(origin.x, area.width, 400.0, click.x, true);
    let (y, height) = axis(origin.y, area.height, 620.0, click.y, false);
    (
        PhysicalPosition::new(x, y),
        PhysicalSize::new(width, height),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamps_to_every_edge_at_mixed_dpi_and_negative_origins() {
        for (left, top, width, height, scale, margin) in [
            (0, 0, 1920, 1040, 1.0, 18),
            (-2560, -200, 2560, 1392, 1.5, 27),
            (80, -1080, 1280, 660, 1.25, 23),
            (-800, 650, 800, 540, 2.0, 36),
        ] {
            let origin = PhysicalPosition::new(left, top);
            let area = PhysicalSize::new(width, height);
            for x in [left - 24, left + width as i32 / 2, left + width as i32 + 48] {
                for y in [top - 48, top + height as i32 / 2, top + height as i32 + 48] {
                    let click = PhysicalPosition::new(f64::from(x), f64::from(y));
                    let (pos, size) = placement(click, origin, area, scale);
                    assert!(pos.x >= left + margin as i32 && pos.y >= top + margin as i32);
                    assert!(pos.x + size.width as i32 <= left + (width - margin) as i32);
                    assert!(pos.y + size.height as i32 <= top + (height - margin) as i32);
                    assert_eq!(size.width, ((400.0 * scale) as u32).min(width - 2 * margin));
                    assert_eq!(
                        size.height,
                        ((620.0 * scale) as u32).min(height - 2 * margin)
                    );
                }
            }
        }
    }
}
