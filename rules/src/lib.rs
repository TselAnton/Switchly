#![forbid(unsafe_code)]

#[derive(Debug, Default, PartialEq, Eq)]
pub enum Route {
    #[default]
    Windows,
    Managed,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Host,
    Client,
}
#[derive(Debug, Default)]
pub struct Startup {
    pub route: Route,
    pub role: Option<Role>,
    pub selected: Option<String>,
}
pub mod display;
pub mod input;
pub mod timing;
impl Startup {
    pub fn start(&mut self, role: Role, target: &str) -> bool {
        if self.role.is_some() || (role == Role::Client && target.trim().is_empty()) {
            return false;
        }
        self.role = Some(role);
        true
    }
    pub fn stop(&mut self) {
        self.role = None;
        self.route = Route::Windows;
    }
}
pub mod pointer;
pub mod wire;
impl Startup {
    pub fn retry(&self, busy: bool, suspended: bool) -> bool {
        self.role.is_some() && !busy && !suspended
    }
}
pub mod layout;
pub mod recovery;
impl Startup {
    pub fn capture_ended(&mut self, emergency: bool) {
        self.route = Route::Windows;
        if emergency {
            self.stop()
        }
    }
}
pub mod clipboard;
