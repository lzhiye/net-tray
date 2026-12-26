fn main() {
    let mut res = winres::WindowsResource::new();
    res.set_icon("icon.ico");
    res.compile().expect("winres: 嵌入 icon.ico 失败");
}
