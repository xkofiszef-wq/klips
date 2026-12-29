fn main() {
	winresource::WindowsResource::new()
		.set_icon_with_id("installer/klips.ico", "1")
		.set_icon_with_id("installer/idle.ico", "2")
		.set("FileDescription", "Klips")
		.set("ProductName", "Klips")
		.compile()
		.unwrap();
}
