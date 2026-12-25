"""Compose Mana Moe's two independent sticker masters on the 108 dp canvas."""
import math

from PIL import Image, ImageFilter


def resize_sticker(image, placement, resolution):
    """Resample both axes uniformly in premultiplied alpha, including edge padding."""
    alpha_box = image.getchannel("A").point(lambda value: 255 if value >= 128 else 0).getbbox()
    width, height = alpha_box[2] - alpha_box[0], alpha_box[3] - alpha_box[1]
    reference = width if placement["measure"] == "width" else max(width, height)
    scale = placement["nominal_px"] / reference
    padded = image.crop(placement["source_crop"]).convert("RGBa")
    out_w, out_h = math.floor(padded.width * scale), math.floor(padded.height * scale)
    dx, dy = (padded.width - out_w / scale) / 2, (padded.height - out_h / scale) / 2
    return padded.resize((out_w * resolution, out_h * resolution), Image.Resampling.LANCZOS,
                         box=(dx, dy, padded.width - dx, padded.height - dy)).convert("RGBA")


def separate_badge(sticker, settings, resolution):
    alpha = sticker.getchannel("A")
    edge = alpha.filter(ImageFilter.MaxFilter(2 * settings["radius_px"] * resolution + 1))
    edge = edge.filter(ImageFilter.GaussianBlur(settings["blur_px"] * resolution))
    shadow = Image.new("L", sticker.size)
    offset = tuple(v * resolution for v in settings["offset_px"])
    shadow.paste(edge.point(lambda value: round(value * settings["opacity"])), offset)
    base = Image.new("RGBA", sticker.size, tuple(settings["rgb"]))
    base.putalpha(shadow)
    return Image.alpha_composite(base, sticker)


def render_layout(main, mascot, layout, resolution=1):
    size = layout["canvas_px"] * resolution
    foreground = Image.new("RGBA", (size, size))
    for name, source in (("main", main), ("badge", mascot)):
        placement = layout[name]
        sticker = resize_sticker(source, placement, resolution)
        if name == "badge":
            sticker = separate_badge(sticker, placement["separator"], resolution)
        origin = tuple(v * resolution for v in placement["origin_px"])
        foreground.alpha_composite(sticker, origin)
    return foreground
