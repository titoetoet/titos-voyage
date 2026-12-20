# Prompt vẽ tranh cho layout Wibu

Bộ prompt để tạo tranh cho các ô tranh (`art-*.png`) của layout Wibu, theo tinh thần mockup: một thế giới đồng quê dễ thương, nét mực manga, linh vật của pack ở khắp nơi. Kích thước ô, cách Titos đặt tranh: xem [wibu-brief.md](wibu-brief.md), mục "Tranh cho layout Wibu".

> **Bắt buộc: tự sáng tác.** Mockup dùng Totoro, mèo xe buýt, bồ hóng, bìa phim Ghibli, logo Kindle: **không** đưa những thứ đó (hay tên chúng, hay "Ghibli / Miyazaki style") vào prompt. Prompt dưới đây chỉ mô tả linh vật của pack và một phong cảnh chung chung.

## 1. Khối dùng chung (dán vào đầu mọi prompt)

**Linh vật** (giữ y hệt mọi tranh, khớp `ui-logo.svg` của pack):

```
MASCOT: "Titos", an original chubby round forest creature, pear-shaped body, two tall soft
rabbit-like ears, a single small leaf on top of its head, short whiskers, tiny round eyes,
a light belly patch, stubby arms and feet. Friendly, sleepy, gentle. Sometimes with two
tiny look-alike friends (small, same design, one white, one gray).
```

**Phong cách + ràng buộc e-ink:**

```
STYLE: black-and-white manga ink illustration, clean confident brush lines with varying
weight, flat gray tones and screentone dot shading, pure white paper background, lots of
empty white space, cozy countryside picture-book mood, slightly chibi proportions.
Grayscale only, high contrast, no color, no gradients, no soft airbrush, no photo texture,
no text, no letters, no logos, no frame, no border.
```

**Negative prompt** (với công cụ có ô riêng; Midjourney: `--no …`):

```
color, gradient, blur, glow, photorealistic, 3d render, text, watermark, signature, logo,
frame, border, Totoro, Catbus, soot sprites, Ghibli, Miyazaki, Pikachu, Doraemon, Kindle
```

## 2. Prompt từng ô

Tỉ lệ ghi theo khung của Titos; công cụ không ra đúng tỉ lệ thì tạo rộng hơn rồi cắt (mục 3).

### `art-banner.png`: dải đầu trang, 900 × 190 (≈ 4.7 : 1)

Tranh nằm bên phải logo "Titos", canh góc dưới phải: **mép trái để trắng dần**, nhân vật dồn về giữa–phải.

```
[MASCOT] [STYLE]
Wide panoramic banner. A big old tree on the right whose leafy branches reach across the
top edge; under it the large mascot naps peacefully against the trunk, holding a big leaf
over its head like a parasol, eyes closed, a small "z z". Two tiny friends sit beside it.
Far right: a small thatched-roof country cottage. Low grass, a few wildflowers and falling
leaves along the bottom edge. The left third fades into empty white paper with only a few
drifting leaves. Horizon low, everything resting on the bottom edge.
Aspect ratio 5:1 (or 3:1 then crop).
```

### `art-reading.png`: bên phải thẻ "Reading", 360 × 260 (≈ 1.4 : 1)

```
[MASCOT] [STYLE]
The mascot sits on a grassy hill reading an open book, completely absorbed, one ear
flopped over. A small paper kite on a string floats above; two puffy cartoon clouds behind.
A couple of leaves drift past the pages. Ground and grass along the bottom edge; open white
sky above. Composition anchored to the bottom right.
Aspect ratio 4:3.
```

### `art-insights.png`: góc trên phải thẻ Insights, 180 × 80 (≈ 2.25 : 1)

Rất nhỏ (cỡ một con tem): **ít nét, nét dày**, không chi tiết vụn.

```
[MASCOT] [STYLE]
Tiny vignette: the mascot sitting on a short tree stump, proudly holding up a single leaf
like a trophy, a small sparkle star beside it. Very simple, thick bold outlines, minimal
detail, readable at very small size, lots of white around it.
Aspect ratio 2:1.
```

### `art-suggestions.png`: cột phải dưới thẻ Insights, 470 × 330 (≈ 1.4 : 1)

Tranh nằm **ngoài thẻ, trên nền**: không vẽ khung, mép tranh tan vào giấy trắng.

```
[MASCOT] [STYLE]
The large mascot seen from behind, standing on a winding country path holding a leaf
umbrella, with its two tiny friends beside it, looking toward a gentle hill topped with a
small village and a wooden signpost with blank arrow boards. A few wildflowers by the path,
light rain lines optional. Path and grass at the bottom edge, white sky above, the image
edges dissolve into white paper (vignette to white, no frame).
Aspect ratio 3:2.
```

### `art-corner.png`: góc dưới trái, cạnh thanh điều hướng, 220 × 150 (≈ 3 : 2)

Tranh nhỏ **trên nền**, canh **góc dưới trái** (không phải dưới phải như các tranh khác). Titos chưa có tranh mặc định cho ô này: không có file thì góc để trống.

```
[MASCOT] [STYLE]
Tiny vignette: the two tiny friends sitting in a tuft of grass with a few flowers and a
small mushroom, one waving. Very simple, thick bold outlines, minimal detail, readable at
very small size, grass along the bottom edge, white all around, no frame.
Aspect ratio 3:2.
```

### Tuỳ chọn: hình nền cả màn hình (`home.picture`), 1264 × 1680

Ở layout Wibu, hình của người dùng (Settings → Home → Home picture → Pictures, thư mục `wallpapers/home`) hiện ở **khe giữa các thẻ** (thẻ vẫn trắng đè lên), Titos tự làm nhạt nếu hình đậm. Nên vẽ **chi tiết ở mép, giữa để trống**:

```
[MASCOT] [STYLE]
Tall portrait page decoration. Leafy tree branches framing the top corners, a low line of
grass, flowers and pebbles along the very bottom with the tiny friends peeking out at the
bottom left, falling leaves scattered sparsely. The whole middle of the page stays pure
empty white paper. Very light line work, thin lines, sparse screentone.
Aspect ratio 3:4.
```

## 3. Hậu kỳ (bắt buộc trước khi chép vào pack)

1. **Cắt** đúng tỉ lệ khung (banner 900 × 190, reading 360 × 260, insights 180 × 80, suggestions 470 × 330, corner 220 × 150), chủ thể sát mép **dưới** và **phải** (corner: **dưới** và **trái**): Titos canh tranh vào góc dưới phải (corner: dưới trái).
2. **Xám**: chuyển grayscale.
3. **Levels**: nền về trắng tuyệt đối (mọi điểm sáng hơn ~#F0 → #FFFFFF), nét về gần đen. Xám ở giữa chỉ giữ vài mức rõ (e-ink 16 mức: xám mịn sẽ thành sọc).
4. **Resize** đúng kích thước khung (hoặc ×2 nếu muốn sắc hơn: Titos thu nhỏ giữ tỉ lệ), lưu **PNG 8-bit gray**.
5. Đặt tên `art-banner.png`, `art-reading.png`, `art-insights.png`, `art-suggestions.png`, `art-corner.png`, chép vào thư mục pack (`/mnt/us/icons/wibu/`) cạnh các `ui-*.svg`. Thiếu file nào thì Titos dùng tranh mặc định của nó (`assets/icons/art-*.png`).
6. Xem thử: Settings → Home → Home layout → Wibu, Icons → wibu; tranh đổi khi rời Settings. Nhìn ở khoảng cách đọc: nếu tranh tranh giành với chữ (bìa sách, số liệu), làm nhạt nét / bớt mảng xám.

## 4. Mẹo theo công cụ

- **Midjourney**: dán prompt, thêm `--ar 5:1` (banner), `--ar 4:3`, `--ar 2:1`, `--ar 1:1`, `--style raw --no color, text, frame`. Dùng `--cref` với ảnh linh vật đã chọn để giữ nhân vật giống nhau giữa các tranh.
- **ChatGPT / DALL·E, Gemini**: tạo tranh linh vật trước ("character sheet, front/side/back, same STYLE"), rồi mỗi ô yêu cầu "same character as the reference image".
- **Stable Diffusion**: thêm `lineart, manga, monochrome, screentone, white background` vào prompt, negative như mục 1; nếu có LoRA lineart thì dùng.
- Không ra đúng tỉ lệ dài (banner 5:1): tạo 3:1 hoặc 16:9 rồi cắt phần trên, hoặc outpaint sang trái bằng giấy trắng.
