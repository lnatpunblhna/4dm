use super::*;
use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;

pub(super) type Portraits = BTreeMap<Id, (String, Picture)>;

pub(super) fn load<'a>(
    client: &Client,
    mut images: Portraits,
    people: impl Iterator<Item = &'a V>,
) -> Result<Portraits, String> {
    let mut keep = BTreeSet::new();
    let mut fetch = BTreeSet::new();
    for person in people {
        let uid = id(person);
        if let Some(rev) = person["avatar"].as_str() {
            keep.insert(uid);
            if !images.get(&uid).is_some_and(|(old, _)| old == rev) {
                fetch.insert(uid);
            }
        }
    }
    images.retain(|n, _| keep.contains(n) && !fetch.contains(n));
    for ids in fetch.into_iter().collect::<Vec<_>>().chunks(100) {
        for p in list(client.rpc(json!({"op":"avatars","ids":ids}))?) {
            let uid = id(&p);
            if !ids.contains(&uid) {
                continue;
            }
            if let Ok(bytes) = STANDARD.decode(p["pixels"].as_str().unwrap_or_default())
                && bytes.len() == 96 * 96 * 4
                && let Some(img) = image::RgbaImage::from_raw(96, 96, bytes)
            {
                images.insert(uid, (st(&p, "avatar"), picture(img.into())));
            }
        }
    }
    Ok(images)
}

fn prepare(file: PathBuf) -> Result<String, String> {
    const LIMIT: u64 = 8 * 1024 * 1024;
    let mut data = Vec::new();
    std::fs::File::open(file)
        .and_then(|f| f.take(LIMIT + 1).read_to_end(&mut data))
        .map_err(|_| "无法读取头像")?;
    if data.len() as u64 > LIMIT {
        return Err("头像文件不能超过 8 MiB".into());
    }
    let mut reader = image::ImageReader::new(std::io::Cursor::new(data))
        .with_guessed_format()
        .map_err(|_| "无法识别图片")?;
    if !matches!(
        reader.format(),
        Some(image::ImageFormat::Png | image::ImageFormat::Jpeg)
    ) {
        return Err("请使用 PNG 或 JPEG 头像".into());
    }
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(96 * 1024 * 1024);
    reader.limits(limits);
    let img = reader.decode().map_err(|_| "图片过大或无法解码")?;
    let side = img.width().min(img.height());
    if side == 0 {
        return Err("图片为空".into());
    }
    let cropped = img.crop_imm(
        (img.width() - side) / 2,
        (img.height() - side) / 2,
        side,
        side,
    );
    Ok(STANDARD.encode(
        cropped
            .resize_exact(96, 96, image::imageops::FilterType::Triangle)
            .into_rgba8()
            .into_raw(),
    ))
}

impl Desk {
    pub(super) fn choose_avatar(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: None,
        });
        let rev = self.rev;
        cx.spawn(async move |weak, cx| {
            let Ok(Ok(Some(files))) = picker.await else {
                return;
            };
            let Some(path) = files.into_iter().next() else {
                return;
            };
            let result = cx
                .background_executor()
                .spawn(async move { prepare(path) })
                .await;
            let _ = weak.update(cx, |s, cx| {
                if s.rev != rev
                    || s.modal != Some(Dialog::Settings)
                    || s.section != Section::Account
                    || s.busy
                {
                    return;
                }
                match result {
                    Ok(pixels) => s.run(json!({"op":"set_avatar","pixels":pixels}), cx),
                    Err(e) => s.error = e,
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn portrait(&self, person: &V, size: f32) -> Div {
        let mut view = div()
            .relative()
            .size(px(size))
            .flex_shrink_0()
            .child(self.avatar(id(person), size));
        if let Some(online) = person["online"].as_bool() {
            view = view.child(
                div()
                    .absolute()
                    .bottom_0()
                    .right_0()
                    .rounded_full()
                    .size(px(11.))
                    .border_2()
                    .border_color(rgb(PANEL))
                    .bg(rgb(if online { MINT } else { 0x727985 })),
            );
        }
        view
    }

    pub(super) fn install_data(&mut self, data: Data) {
        for (n, (rev, img)) in std::mem::take(&mut self.data.portraits) {
            if !data.portraits.get(&n).is_some_and(|(v, _)| v == &rev) {
                self.retired.push(img);
            }
        }
        self.data = data;
    }
}

#[cfg(test)]
mod tests {
    use super::prepare;
    use base64::{Engine, engine::general_purpose::STANDARD};
    #[test]
    fn avatar_is_center_cropped_and_encoded_as_fixed_rgba() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("photo.png");
        let photo = image::RgbaImage::from_fn(300, 100, |x, _| {
            image::Rgba(if (100..200).contains(&x) {
                [0, 200, 10, 255]
            } else {
                [255, 0, 0, 255]
            })
        });
        photo.save(&path).unwrap();
        let data = STANDARD.decode(prepare(path.clone()).unwrap()).unwrap();
        assert_eq!(data.len(), 96 * 96 * 4);
        assert!(
            data.as_chunks::<4>()
                .0
                .iter()
                .all(|v| *v == [0, 200, 10, 255])
        );
        std::fs::write(&path, b"not a png").unwrap();
        assert!(prepare(path).is_err());
    }
}
