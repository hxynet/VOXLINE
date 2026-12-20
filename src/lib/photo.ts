/**
 * 遥控器照片去底。
 *
 * 厂商照片多数是浅灰白底（不是 PNG 透明），直接放在浅色页面上会露出一块
 * 略暗的方块。这里在加载时把接近白色的像素抠成透明，边缘做一点羽化，
 * 深色/浅色主题下都与页面底色融合。
 */
export async function transparentizePhoto(src: string): Promise<string> {
  if (!src)
    return src;
  const image = new Image();
  image.src = src;
  try {
    await image.decode();
  } catch {
    return src;
  }
  if (!image.naturalWidth || !image.naturalHeight)
    return src;

  const canvas = document.createElement("canvas");
  canvas.width = image.naturalWidth;
  canvas.height = image.naturalHeight;
  const context = canvas.getContext("2d");
  if (!context)
    return src;
  context.drawImage(image, 0, 0);

  try {
    const frame = context.getImageData(0, 0, canvas.width, canvas.height);
    const pixels = frame.data;
    // 236 以上视为背景，205~236 之间线性羽化，避免硬边。
    const solid = 236;
    const feather = 205;
    for (let index = 0; index < pixels.length; index += 4) {
      const lowest = Math.min(pixels[index], pixels[index + 1], pixels[index + 2]);
      if (lowest >= solid) {
        pixels[index + 3] = 0;
      } else if (lowest >= feather) {
        const ratio = (solid - lowest) / (solid - feather);
        pixels[index + 3] = Math.round(pixels[index + 3] * ratio);
      }
    }
    context.putImageData(frame, 0, 0);
    return canvas.toDataURL("image/png");
  } catch {
    // 跨域画布等异常时保持原图。
    return src;
  }
}
