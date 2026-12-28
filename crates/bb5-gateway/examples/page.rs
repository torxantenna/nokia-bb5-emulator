//! Shows how a website looks to the phone: cargo run --release -p bb5-gateway --example page -- example.com [picture]

use bb5_core::net::web::Web;
use bb5_gateway::Gateway;
use std::io::Write;

fn main() {
    let mut args = std::env::args().skip(1);
    let site = args.next().expect("the address of a page, without https://");
    let accept = if args.next().is_some() { "image/*" } else { "text/html" };
    let (mut web, mut gateway) = (Web::default(), Gateway::default());
    web.online = true;
    web.read(&mut format!("GET http://{site} HTTP/1.1\r\nAccept: {accept}\r\n\r\n").into_bytes());
    gateway.exchange(&mut web);
    if let Some((id, answer)) = gateway.wait() {
        web.answer(id, answer);
    }
    for (_, bytes, _) in web.ready() {
        std::io::stdout().write_all(&bytes).unwrap();
    }
}
