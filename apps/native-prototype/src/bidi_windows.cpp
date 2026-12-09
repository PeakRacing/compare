#ifndef NOMINMAX
#define NOMINMAX
#endif
#include <d2d1.h>
#include <dwrite.h>
#include <wincodec.h>
#include <wrl/client.h>

#include <algorithm>
#include <cstdint>
#include <unordered_map>
#include <vector>

using Microsoft::WRL::ComPtr;

namespace {

struct Style {
    std::uint32_t start, length, rgba, bold, italic;
};

struct Line {
    std::uint32_t length;
    float height;
};

struct Rect {
    float x, y, width, height;
};

struct Caret {
    float x, y;
    std::uint32_t level;
};

struct Hit {
    std::uint32_t start, length, trailing;
};

struct Layout {
    ComPtr<IDWriteTextLayout> text;
    std::vector<Style> styles;
    std::uint32_t units, rgba;
};

class Apartment {
public:
    Apartment() : status(CoInitializeEx(nullptr, COINIT_MULTITHREADED)) {}
    ~Apartment() {
        if (SUCCEEDED(status)) CoUninitialize();
    }
    bool ready() const { return SUCCEEDED(status) || status == RPC_E_CHANGED_MODE; }

private:
    HRESULT status;
};

// Drawing effects hold references to brushes of the current D2D target. Clear
// them on every exit, including a partial brush or effect setup failure.
struct ClearEffects {
    Layout& layout;
    ~ClearEffects() {
        if (!layout.styles.empty()) {
            layout.text->SetDrawingEffect(nullptr, {0, layout.units});
        }
    }
};

D2D1_COLOR_F color(std::uint32_t rgba) {
    constexpr float scale = 1.f / 255.f;
    return D2D1::ColorF(
        static_cast<float>(rgba & 255) * scale,
        static_cast<float>((rgba >> 8) & 255) * scale,
        static_cast<float>((rgba >> 16) & 255) * scale,
        static_cast<float>(rgba >> 24) * scale);
}

bool bitmap_pixels(Layout& layout, float x, float y, float dpi, std::uint32_t width,
                   std::uint32_t height, std::uint32_t size, std::uint8_t* pixels) {
    Apartment apartment;
    ComPtr<ID2D1Factory> draw;
    ComPtr<IWICImagingFactory> imaging;
    if (!apartment.ready() || FAILED(D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, draw.GetAddressOf()))
        || FAILED(CoCreateInstance(CLSID_WICImagingFactory, nullptr,
            CLSCTX_INPROC_SERVER, IID_PPV_ARGS(imaging.GetAddressOf())))) return false;

    ComPtr<IWICBitmap> bitmap;
    if (FAILED(imaging->CreateBitmap(width, height, GUID_WICPixelFormat32bppPBGRA,
                                    WICBitmapCacheOnLoad, &bitmap))) return false;
    const auto props = D2D1::RenderTargetProperties(
        D2D1_RENDER_TARGET_TYPE_SOFTWARE,
        D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_PREMULTIPLIED), dpi, dpi);
    ComPtr<ID2D1RenderTarget> target;
    if (FAILED(draw->CreateWicBitmapRenderTarget(bitmap.Get(), props, &target))) return false;

    std::unordered_map<std::uint32_t, ComPtr<ID2D1SolidColorBrush>> brushes;
    const auto brush = [&](std::uint32_t rgba) -> ID2D1SolidColorBrush* {
        auto& value = brushes[rgba];
        if (!value && FAILED(target->CreateSolidColorBrush(color(rgba), value.GetAddressOf()))) {
            return nullptr;
        }
        return value.Get();
    };
    ClearEffects effects{layout};
    auto* base = brush(layout.rgba);
    if (!base) return false;
    for (const auto& style : layout.styles) {
        auto* span = brush(style.rgba);
        if (!span || FAILED(layout.text->SetDrawingEffect(span, {style.start, style.length}))) {
            return false;
        }
    }

    target->SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
    target->BeginDraw();
    target->Clear(D2D1::ColorF(0.f, 0.f, 0.f, 0.f));
    target->DrawTextLayout(D2D1::Point2F(-x, -y), layout.text.Get(), base,
                           D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT);
    if (FAILED(target->EndDraw())) return false;
    if (FAILED(bitmap->CopyPixels(nullptr, width * 4, size, pixels))) return false;

    // GPUI blends images with SRC_ALPHA. WIC returns premultiplied BGRA.
    for (std::uint32_t i = 0; i < size; i += 4) {
        const auto alpha = static_cast<unsigned>(pixels[i + 3]);
        if (alpha && alpha < 255) {
            for (std::uint32_t channel = 0; channel < 3; ++channel) {
                const auto scaled = (pixels[i + channel] * 255u + alpha / 2u) / alpha;
                pixels[i + channel] = static_cast<std::uint8_t>(std::min(scaled, 255u));
            }
        }
    }
    return true;
}

} // namespace

extern "C" Layout* ccmp_bidi_create(const wchar_t* text, std::uint32_t units,
                                   const wchar_t* family, float font_size, float line_height,
                                   float wrap_width, float tab_width, std::uint32_t rgba,
                                   const Style* styles, std::uint32_t style_count) noexcept {
    try {
        ComPtr<IDWriteFactory> factory;
        if (FAILED(DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED, __uuidof(IDWriteFactory),
                    reinterpret_cast<IUnknown**>(factory.GetAddressOf())))) return nullptr;
        ComPtr<IDWriteTextFormat> format;
        if (FAILED(factory->CreateTextFormat(family, nullptr, DWRITE_FONT_WEIGHT_REGULAR,
                DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, font_size, L"en-us", &format))
            || FAILED(format->SetReadingDirection(DWRITE_READING_DIRECTION_LEFT_TO_RIGHT))
            || FAILED(format->SetWordWrapping(wrap_width > 0 ? DWRITE_WORD_WRAPPING_EMERGENCY_BREAK
                                                            : DWRITE_WORD_WRAPPING_NO_WRAP))
            || FAILED(format->SetIncrementalTabStop(tab_width))) return nullptr;
        const auto baseline = std::min(font_size * 0.8f + (line_height - font_size) * 0.5f,
                                       line_height);
        if (FAILED(format->SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, line_height, baseline))) {
            return nullptr;
        }

        ComPtr<IDWriteTextLayout> layout;
        if (FAILED(factory->CreateTextLayout(text, units, format.Get(),
                                            std::max(wrap_width, 1.f), line_height, &layout))) {
            return nullptr;
        }
        for (std::uint32_t i = 0; i < style_count; ++i) {
            const auto& style = styles[i];
            const DWRITE_TEXT_RANGE range{style.start, style.length};
            if (FAILED(layout->SetFontWeight(style.bold ? DWRITE_FONT_WEIGHT_BOLD : DWRITE_FONT_WEIGHT_REGULAR, range))
                || FAILED(layout->SetFontStyle(style.italic ? DWRITE_FONT_STYLE_ITALIC : DWRITE_FONT_STYLE_NORMAL, range))) {
                return nullptr;
            }
        }
        std::vector<Style> owned_styles;
        if (style_count > 0) owned_styles.assign(styles, styles + style_count);
        return new Layout{std::move(layout), std::move(owned_styles), units, rgba};
    } catch (...) {
        return nullptr;
    }
}

extern "C" void ccmp_bidi_release(Layout* layout) noexcept { delete layout; }

extern "C" bool ccmp_bidi_metrics(const Layout* layout, float* width, float* height) noexcept {
    DWRITE_TEXT_METRICS info{};
    if (FAILED(layout->text->GetMetrics(&info))) return false;
    *width = info.widthIncludingTrailingWhitespace;
    *height = info.height;
    return true;
}

extern "C" std::uint32_t ccmp_bidi_lines(const Layout* layout, Line* lines,
                                        std::uint32_t capacity) noexcept {
    try {
        std::vector<DWRITE_LINE_METRICS> metrics(capacity);
        std::uint32_t count = 0;
        const auto status = layout->text->GetLineMetrics(metrics.data(), capacity, &count);
        if (status == HRESULT_FROM_WIN32(ERROR_INSUFFICIENT_BUFFER)) return count;
        if (FAILED(status)) return 0;
        for (std::uint32_t i = 0; i < count; ++i) lines[i] = {metrics[i].length, metrics[i].height};
        return count;
    } catch (...) {
        return 0;
    }
}

extern "C" bool ccmp_bidi_caret(const Layout* layout, std::uint32_t position,
                                bool trailing, Caret* caret) noexcept {
    float x = 0.f, y = 0.f;
    DWRITE_HIT_TEST_METRICS hit{};
    if (FAILED(layout->text->HitTestTextPosition(position, trailing, &x, &y, &hit))) return false;
    *caret = {x, hit.top, hit.bidiLevel};
    return true;
}

extern "C" bool ccmp_bidi_hit(const Layout* layout, float x, float y, Hit* hit) noexcept {
    BOOL trailing = false, inside = false;
    DWRITE_HIT_TEST_METRICS info{};
    if (FAILED(layout->text->HitTestPoint(x, y, &trailing, &inside, &info))) return false;
    *hit = {info.textPosition, info.length, static_cast<std::uint32_t>(trailing != 0)};
    return true;
}

extern "C" std::uint32_t ccmp_bidi_rects(const Layout* layout, std::uint32_t start,
                                        std::uint32_t length, Rect* rects,
                                        std::uint32_t capacity) noexcept {
    try {
        std::vector<DWRITE_HIT_TEST_METRICS> metrics(capacity);
        std::uint32_t count = 0;
        const auto status = layout->text->HitTestTextRange(start, length, 0.f, 0.f,
                                                         metrics.data(), capacity, &count);
        if (status == HRESULT_FROM_WIN32(ERROR_INSUFFICIENT_BUFFER)) return count;
        if (FAILED(status)) return 0;
        for (std::uint32_t i = 0; i < count; ++i) {
            const auto& metric = metrics[i];
            rects[i] = {metric.left, metric.top, metric.width, metric.height};
        }
        return count;
    } catch (...) {
        return 0;
    }
}

extern "C" bool ccmp_bidi_raster(Layout* layout, float x, float y, float dpi,
                                 std::uint32_t width, std::uint32_t height,
                                 std::uint32_t size, std::uint8_t* pixels) noexcept {
    if (std::uint64_t(width) * height * 4u != size || size == 0) return false;
    try {
        return bitmap_pixels(*layout, x, y, dpi, width, height, size, pixels);
    } catch (...) {
        return false;
    }
}
