//! 容错迁移测试：二进制、损坏文件、深层目录混在一起时，sync / lint / recall 都不中断。

use std::fs;

use quillbox_core::Project;

fn tmpdir(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("qb-res-{name}-{}", uuid::Uuid::new_v4().simple()));
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn sync_survives_binary_corrupt_and_deep_files() {
    let root = tmpdir("mixed");
    let p = Project::init(&root).unwrap();

    // 含 NUL 的二进制：应被跳过，不能让整轮 sync 失败
    fs::write(root.join(".quillbox/docs/二进制.bin"), [0u8, 1, 2, 255, 0, 7]).unwrap();
    // 损坏的 md（非法 UTF-8）：回退 GB18030 解码或跳过，同样不能中断
    fs::write(root.join(".quillbox/docs/损坏.md"), [0xFF, 0xFE, 0x80, 0x81]).unwrap();
    // 深层目录
    let deep = root.join(".quillbox/docs/深层/a/b/c/d/e");
    fs::create_dir_all(&deep).unwrap();
    fs::write(
        deep.join("深层文档.md"),
        "# 深层文档\n\n深层目录里的正常内容，用于验证递归扫描。\n",
    )
    .unwrap();
    // 正常文档
    fs::write(
        root.join(".quillbox/docs/正常.md"),
        "# 正常\n\n这是正常的文档内容，包含缓存相关的说明。\n",
    )
    .unwrap();

    let rep = p.sync().unwrap();
    assert!(rep.indexed >= 2, "sync 应成功并索引可读文件: {rep:?}");

    let idx = p.index().unwrap();
    assert!(idx
        .by_path(".quillbox/docs/深层/a/b/c/d/e/深层文档.md")
        .unwrap()
        .is_some());
    assert!(idx.by_path(".quillbox/docs/正常.md").unwrap().is_some());
    assert!(
        idx.by_path(".quillbox/docs/二进制.bin").unwrap().is_none(),
        "二进制文件应被跳过"
    );

    // lint 与 recall 不 panic
    let _ = quillbox_core::lint::lint(&p, &idx).unwrap();
    assert!(!idx.search_chunks("深层目录", 5).unwrap().is_empty());

    // 再次 sync 仍幂等、不中断
    let again = p.sync().unwrap();
    assert!(again.indexed >= 2);
}
