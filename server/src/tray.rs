use std::{path::Path, process::Command, thread};
use tao::{
    event::{Event, StartCause},
    event_loop::{ControlFlow, EventLoopBuilder},
    platform::macos::{ActivationPolicy, EventLoopExtMacOS},
};
use tray_icon::{
    menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem},
    Icon, TrayIconBuilder,
};

/// The Kestrel mark: a falcon seen from above with swept wings, on a 64x64 grid.
/// Keep in sync with web/src/Logo.tsx and web/public/favicon.svg.
fn falcon() -> Vec<(f32, f32)> {
    type P = (f32, f32);
    let right: [(P, P, P); 6] = [
        ((35.5, 6.0), (37.0, 11.0), (37.0, 16.0)),
        ((44.0, 13.0), (57.0, 20.0), (61.0, 38.0)),
        ((54.0, 35.0), (46.0, 35.0), (39.0, 33.0)),
        ((39.0, 40.0), (38.0, 45.0), (38.0, 48.0)),
        ((41.0, 52.0), (42.0, 56.0), (41.0, 61.0)),
        ((38.0, 58.0), (35.0, 56.0), (32.0, 54.0)),
    ];
    let mut pts: Vec<P> = vec![(32.0, 4.0)];
    let mut cur: P = (32.0, 4.0);
    for (c1, c2, end) in right {
        for k in 1..=24 {
            let t = k as f32 / 24.0;
            let u = 1.0 - t;
            let f = |a: f32, b: f32, c: f32, d: f32| u * u * u * a + 3.0 * u * u * t * b + 3.0 * u * t * t * c + t * t * t * d;
            pts.push((f(cur.0, c1.0, c2.0, end.0), f(cur.1, c1.1, c2.1, end.1)));
        }
        cur = end;
    }
    // Mirror the right half for the left wing and tail.
    let left: Vec<P> = pts[1..pts.len() - 1].iter().rev().map(|(x, y)| (64.0 - x, *y)).collect();
    pts.extend(left);
    pts
}

fn inside(poly: &[(f32, f32)], x: f32, y: f32) -> bool {
    let mut c = false;
    for i in 0..poly.len() {
        let ((x1, y1), (x2, y2)) = (poly[i], poly[(i + 1) % poly.len()]);
        if (y1 > y) != (y2 > y) && x < (x2 - x1) * (y - y1) / (y2 - y1) + x1 {
            c = !c;
        }
    }
    c
}

/// Black with an alpha edge: macOS tints template icons for light and dark menu bars.
fn icon() -> Icon {
    const N: u32 = 44;
    const SS: u32 = 4;
    let poly = falcon();
    let mut rgba = Vec::with_capacity((N * N * 4) as usize);
    for y in 0..N {
        for x in 0..N {
            let mut hit = 0u32;
            for a in 0..SS {
                for b in 0..SS {
                    let px = (x as f32 + (a as f32 + 0.5) / SS as f32) * 64.0 / N as f32;
                    let py = (y as f32 + (b as f32 + 0.5) / SS as f32) * 64.0 / N as f32;
                    hit += inside(&poly, px, py) as u32;
                }
            }
            rgba.extend_from_slice(&[0, 0, 0, (hit * 255 / (SS * SS)) as u8]);
        }
    }
    Icon::from_rgba(rgba, N, N).expect("icon dimensions are valid")
}

fn open(url: &str) {
    let _ = Command::new("open").arg(url).status();
}

/// Runs the menu-bar icon on the main thread (macOS requires it) while `server` runs on its own thread.
/// `shutdown` is called when the user picks Quit, then the server thread is joined so cleanup (the tunnel) finishes.
pub fn run(
    local_url: String,
    tunnel_url: Option<String>,
    data_dir: &Path,
    server: thread::JoinHandle<()>,
    shutdown: impl Fn() + Send + 'static,
) -> anyhow::Result<()> {
    let mut event_loop = EventLoopBuilder::<MenuEvent>::with_user_event().build();
    event_loop.set_activation_policy(ActivationPolicy::Accessory);
    let proxy = event_loop.create_proxy();
    MenuEvent::set_event_handler(Some(move |e| {
        let _ = proxy.send_event(e);
    }));

    let menu = Menu::new();
    let status = MenuItem::new("Kestrel is running", false, None);
    let open_local = MenuItem::new("Open Kestrel", true, None);
    let open_tunnel = tunnel_url.as_ref().map(|u| MenuItem::new(format!("Open {u}"), true, None));
    let logs = MenuItem::new("Show data folder", true, None);
    let quit = MenuItem::new("Quit Kestrel", true, None);
    menu.append(&status)?;
    menu.append(&PredefinedMenuItem::separator())?;
    menu.append(&open_local)?;
    if let Some(i) = &open_tunnel {
        menu.append(i)?;
    }
    menu.append(&logs)?;
    menu.append(&PredefinedMenuItem::separator())?;
    menu.append(&quit)?;

    let data_dir = data_dir.to_path_buf();
    let (open_id, quit_id, logs_id) = (open_local.id().clone(), quit.id().clone(), logs.id().clone());
    let tunnel_id = open_tunnel.as_ref().map(|i| i.id().clone());
    let mut tray = None;
    let mut server = Some(server);

    event_loop.run(move |event, _, flow| {
        *flow = ControlFlow::Wait;
        match event {
            Event::NewEvents(StartCause::Init) => {
                tray = TrayIconBuilder::new()
                    .with_menu(Box::new(menu.clone()))
                    .with_icon_templated(icon())
                    .with_tooltip("Kestrel")
                    .build()
                    .ok();
            }
            Event::UserEvent(e) => {
                if e.id == open_id {
                    open(&local_url);
                } else if Some(&e.id) == tunnel_id.as_ref() {
                    open(tunnel_url.as_deref().unwrap_or_default());
                } else if e.id == logs_id {
                    let _ = Command::new("open").arg(&data_dir).status();
                } else if e.id == quit_id {
                    shutdown();
                    if let Some(s) = server.take() {
                        let _ = s.join();
                    }
                    tray.take();
                    *flow = ControlFlow::Exit;
                }
            }
            _ => {}
        }
    });
}
