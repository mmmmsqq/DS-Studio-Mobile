// Gridline — "plasma" pack: the Serum-2-style Synth page (the OSC page).
//
// The 1280 x 800 form is laid out as Serum 2's OSC page: light blue-grey module header
// bands and knob strips on dark slate cards, cyan accents, lime values.
//   Row 1 (y 50..402)   SUB | OSC A | OSC B | OSC C | NOISE | FILTER 1 | FILTER 2
//   Row 2 (y 410..662)  MACROS | ENV 1-4 | LFO 1-10 | VELO/NOTE (right column, top)
//   Row 3 (y 666..795)  CLIP | ARP | keyboard + transpose/key/scale/swing | VOICING (right column)
#include <algorithm>
#include <cmath>
#include <cstdint>
#include <cstdio>
#include <cstring>
#include <string>
#include <vector>

#include "../../app/Theme.h"
#include "../../app/Widgets.h"
#include "../../core/I18n.h"
#include "../../third_party/imgui/imgui_internal.h"
#include "plasma_dsp.h"
#include "plasma_ui.h"

namespace gl::packs::plasma::ui {

namespace {

// ================================================================== Serum 2 colours
const ImU32 S2_BAND = theme::rgb(0x8193A1);
const ImU32 S2_BAND_HI = theme::rgb(0x95A7B5);
const ImU32 S2_INK = theme::rgb(0x16232C);
const ImU32 S2_INK_DIM = theme::rgb(0x3C4C59);
const ImU32 S2_MUTE_BG = theme::rgb(0x1A242B);
const ImU32 S2_MUTE_HV = theme::rgb(0x24313A);
const ImU32 S2_POWER_ON = theme::rgb(0x79D33C);
const ImU32 S2_POWER_OFF = theme::rgb(0x2B3740);
const ImU32 S2_TAB_BG = theme::rgb(0x272F36);
const ImU32 S2_TAB_HV = theme::rgb(0x2E3840);
const ImU32 S2_TAB_ON = theme::rgb(0x303C45);
const ImU32 S2_TAB_LINE = theme::rgb(0x36424B);

// ================================================================== small helpers
std::string fit(const Ctx& c, const std::string& s, float maxW, float px, bool bold = false) {
  std::string out = s;
  while (out.size() > 1 && textW(c, out.c_str(), px, bold) > maxW) out.pop_back();
  return out;
}

void lineH(const Ctx& c, float x0, float x1, float y, ImU32 col) {
  c.dl->AddLine(c.p(x0, y), c.p(x1, y), col, std::max(1.0f, c.s(1.0f)));
}

// A light blue-grey band (the module cards' header or knob strip), rounded at one edge.
void s2Band(Ctx& c, float x, float y, float w, float h, bool top) {
  c.dl->AddRectFilled(c.p(x, y), c.p(x + w, y + h), S2_BAND, c.s(4.0f),
                      top ? ImDrawFlags_RoundCornersTop : ImDrawFlags_RoundCornersBottom);
  // a thin lighter line along the outer edge
  if (top) lineH(c, x + 4.0f, x + w - 4.0f, y + 1.0f, theme::withAlpha(S2_BAND_HI, 0.8f));
  else lineH(c, x + 4.0f, x + w - 4.0f, y + h - 1.5f, theme::withAlpha(S2_BAND, 0.9f));
}

// The lit square power button at the left of a light header band.
void s2PowerSquare(Ctx& c, int k, float x, float y, float sz) {
  reach(k);
  ImGui::PushID(k);
  ImGui::PushID("s2pwr");
  ImGui::SetCursorScreenPos(c.p(x - 3.5f, y - 3.5f));
  const bool click = ImGui::InvisibleButton("##p", c.F.sz(sz + 7.0f, sz + 7.0f));
  const bool on = val(c, k) >= 0.5, hv = ImGui::IsItemHovered();
  if (click) setv(c, k, on ? 0 : 1);
  const ImVec2 a = c.p(x, y), b = c.p(x + sz, y + sz);
  c.dl->AddRectFilled(a, b, on ? S2_POWER_ON : (hv ? S2_MUTE_HV : S2_POWER_OFF), c.s(3.0f));
  if (on) {
    // the power mark, dark on the green square: an open ring and its tick
    const ImVec2 ctr = c.p(x + sz * 0.5f, y + sz * 0.5f + 0.6f);
    const float rr = c.s(sz * 0.24f);
    c.dl->PathArcTo(ctr, rr, 0.9f, 2.24f + 3.14159265f, 14);
    c.dl->PathStroke(S2_INK, 0, std::max(1.2f, c.s(1.6f)));
    c.dl->AddLine(c.p(x + sz * 0.5f, y + sz * 0.30f), c.p(x + sz * 0.5f, y + sz * 0.55f), S2_INK, std::max(1.2f, c.s(1.6f)));
  } else {
    c.dl->AddRect(a, b, theme::rgb(0x47555F), c.s(3.0f), 0, std::max(1.0f, c.s(1.0f)));
    const ImVec2 ctr = c.p(x + sz * 0.5f, y + sz * 0.5f);
    c.dl->PathArcTo(ctr, c.s(sz * 0.22f), 0.9f, 2.24f + 3.14159265f, 10);
    c.dl->PathStroke(S2_INK_DIM, 0, std::max(1.0f, c.s(1.3f)));
  }
  if (hv) c.a.setHint(paramLongName(k) + (on ? ": on (click: off)" : ": off (click: on)"));
  ImGui::PopID();
  ImGui::PopID();
}

// The dark "M" box at the right of a light header band; turns the module on and off too.
void s2MuteBox(Ctx& c, int k, float x, float y, float w, float h) {
  reach(k);
  ImGui::PushID(k);
  ImGui::PushID("s2mute");
  ImGui::SetCursorScreenPos(c.p(x, y));
  const bool hit = ImGui::InvisibleButton("##m", c.F.sz(w, h));
  const bool on = val(c, k) >= 0.5, hv = ImGui::IsItemHovered();
  if (hit) setv(c, k, on ? 0 : 1);
  c.dl->AddRectFilled(c.p(x, y), c.p(x + w, y + h), hv ? S2_MUTE_HV : S2_MUTE_BG, c.s(3.0f));
  textC(c, x + w * 0.5f, y + (h - sgPx(10.5f)) * 0.5f, "M", on ? S2_BAND : S2_INK_DIM, sgPx(10.5f), true);
  if (hv) c.a.setHint(paramLongName(k) + (on ? ": on (click: off)" : ": off (click: on)"));
  ImGui::PopID();
  ImGui::PopID();
}

// A module card's light header: [power] TITLE ... [...] [M], as Serum 2's module headers.
void s2CardHead(Ctx& c, int enableK, const char* title, float x, float y, float w,
                const std::vector<int>& moreKs = {}, const std::function<void()>& extra = {}) {
  s2Band(c, x + 1.0f, y + 1.0f, w - 2.0f, 26.0f, true);
  s2PowerSquare(c, enableK, x + 7.0f, y + 7.0f, 13.0f);
  text(c, x + 25.0f, y + 6.0f, title, S2_INK, sgPx(12.5f), true);
  const float mw = 18.0f, mh = 14.0f;
  if (!moreKs.empty())
    moreButton(c, "mdots", x + w - mw - 30.0f, y + 6.5f, moreKs, extra, "More settings");
  s2MuteBox(c, enableK, x + w - mw - 6.0f, y + 6.0f, mw, mh);
}

// A dropdown drawn as dark text on a light band (the OSC type in Serum 2's header).
void s2LightChoice(Ctx& c, int k, float x, float y, float w, float h) {
  const ParamDesc* d = pdesc(k);
  if (!d) return;
  reach(k);
  ImGui::PushID(k);
  ImGui::PushID("s2lc");
  ImGui::SetCursorScreenPos(c.p(x, y));
  const bool click = ImGui::InvisibleButton("##c", c.F.sz(w, h));
  const bool hv = ImGui::IsItemHovered();
  const int cur = vali(c, k), n = static_cast<int>(d->choices.size());
  const std::string shown = (cur >= 0 && cur < n) ? d->choices[static_cast<size_t>(cur)] : ptext(c, k);
  if (click) ImGui::OpenPopup("##m");
  const float px = sgPx(12.0f);
  const std::string ls = fit(c, shown, w - 22.f, px, true);
  if (!ls.empty()) text(c, x + 4.f, y + (h - px * 1.35f) * 0.5f, ls.c_str(), hv ? theme::rgb(0x0C181F) : S2_INK, px, true);
  iconArrow(c.dl, c.p(x + w - 9.f, y + h * 0.5f), c.s(5.0f), 3, S2_INK_DIM);
  if (hv) c.a.setHint(paramLongName(k) + ": " + shown);
  if (ImGui::BeginPopup("##m")) {
    for (int i = 0; i < n; ++i)
      if (ImGui::Selectable(d->choices[static_cast<size_t>(i)].c_str(), i == cur)) setv(c, k, i);
    ImGui::EndPopup();
  }
  ImGui::PopID();
  ImGui::PopID();
}

// A dark panel's header bar (MACROS, VOICING): raised strip, name at left, more at right.
void s2PanelHead(Ctx& c, const char* id, const char* title, float x, float y, float w,
                 const std::vector<int>& moreKs, const std::function<void()>& extra) {
  sgRaised(c, x + 4.0f, y + 4.0f, w - 8.0f, 20.0f, false, false, 3.0f);
  text(c, x + 10.0f, y + 8.0f, title, c.P.title, sgPx(11.5f), true);
  if (!moreKs.empty() || extra) moreButton(c, id, x + w - 26.0f, y + 6.0f, moreKs, extra, "More settings");
}

// A Serum 2 tab: dark rounded cell, label at left, the ring glyph at right; selected is lit cyan.
void s2Tab(Ctx& c, float x, float y, float w, float h, const char* label, bool sel, bool hov) {
  c.dl->AddRectFilled(c.p(x, y), c.p(x + w, y + h), sel ? S2_TAB_ON : (hov ? S2_TAB_HV : S2_TAB_BG), c.s(4.0f));
  c.dl->AddRect(c.p(x, y), c.p(x + w, y + h), sel ? theme::rgb(0x4A5A66) : S2_TAB_LINE, c.s(4.0f), 0, std::max(1.0f, c.s(1.0f)));
  const float px = sgPx(11.5f);
  labelBeside(c, x + 9.0f, y, h, label, sel ? c.P.title : c.P.textDim, px, sel);
  // the ring glyph
  const ImVec2 rc = c.p(x + w - 15.0f, y + h * 0.5f);
  const float rr = c.s(6.0f);
  if (sel) {
    c.dl->PathArcTo(rc, rr, 3.7f, 8.9f, 16);
    c.dl->PathStroke(c.P.accent, 0, std::max(1.7f, c.s(2.1f)));
    c.dl->AddCircleFilled(ImVec2(rc.x + c.s(0.2f), rc.y - rr), c.s(1.7f), c.P.accent, 8);
  } else {
    c.dl->AddCircle(rc, rr, theme::rgb(0x5A6874), 18, std::max(1.1f, c.s(1.4f)));
  }
}

// The compact header of the CLIP / ARP panels (row 3): a power glyph and the name.
void s2MiniHead(Ctx& c, const char* id, int enableK, const char* title, float x, float y, float w) {
  reach(enableK);
  ImGui::PushID(id);
  ImGui::SetCursorScreenPos(c.p(x + 4.0f, y + 3.0f));
  const bool hit = ImGui::InvisibleButton("##p", c.F.sz(22.0f, 22.0f));
  const bool on = val(c, enableK) >= 0.5, hv = ImGui::IsItemHovered();
  if (hit) setv(c, enableK, on ? 0 : 1);
  const ImVec2 pc = c.p(x + 15.0f, y + 14.0f);
  const float rr = c.s(5.6f);
  c.dl->PathArcTo(pc, rr, 0.9f, 2.24f + 3.14159265f, 14);
  c.dl->PathStroke(on ? c.P.accent : (hv ? c.P.textDim : c.P.textFaint), 0, std::max(1.5f, c.s(1.9f)));
  c.dl->AddLine(c.p(x + 15.0f, y + 10.0f), c.p(x + 15.0f, y + 14.0f), on ? c.P.accent : (hv ? c.P.textDim : c.P.textFaint), std::max(1.5f, c.s(1.9f)));
  text(c, x + 29.0f, y + 7.0f, title, on ? c.P.title : c.P.textDim, sgPx(12.5f), true);
  if (hv) c.a.setHint(paramLongName(enableK) + (on ? ": on (click: off)" : ": off (click: on)"));
  ImGui::PopID();
  (void)w;
}

// A small two-arrow stepper (prev / next) on a choice parameter.
void stepArrows(Ctx& c, int k, float x, float y) {
  for (int d = 0; d < 2; ++d) {
    const float bx = x + d * 18.f;
    ImGui::PushID(d + 70);
    ImGui::SetCursorScreenPos(c.p(bx, y));
    const bool hit = ImGui::InvisibleButton("##ar", c.F.sz(16.f, 16.f));
    const bool hv = ImGui::IsItemHovered();
    sgRaised(c, bx, y, 16.f, 16.f, hv, false, 2.5f);
    iconArrow(c.dl, c.p(bx + 8.f, y + 8.f), c.s(4.4f), d == 0 ? 0 : 1, hv ? c.P.text : c.P.textDim);
    if (hit) {
      const ParamDesc* pd = pdesc(k);
      if (pd && !pd->choices.empty()) {
        const int n = static_cast<int>(pd->choices.size());
        const int cur = std::clamp(vali(c, k), 0, n - 1);
        setv(c, k, std::clamp(cur + (d == 0 ? -1 : 1), 0, n - 1));
      }
    }
    ImGui::PopID();
  }
}

void waveShape(const Ctx& c, int shape, float x, float y, float w, float h, ImU32 col) {
  constexpr int N = 40;
  std::vector<ImVec2> pts(static_cast<size_t>(N + 1));
  for (int i = 0; i <= N; ++i) {
    const float t = i / static_cast<float>(N);
    pts[static_cast<size_t>(i)] = c.p(x + t * w, y + h * 0.5f - rootWaveAt(shape, t) * h * 0.36f);
  }
  c.dl->AddPolyline(pts.data(), N + 1, col, 0, std::max(1.2f, c.s(1.4f)));
}

void noiseBars(const Ctx& c, float x, float y, float w, float h, ImU32 col, float colourParam) {
  uint32_t sd = 7u + static_cast<uint32_t>(std::lround(colourParam * 100.f));
  auto rn = [&] {
    sd = (sd * 16807u + 13u) % 2147483647u;
    return static_cast<float>(sd) / 2147483647.f;
  };
  const float step = std::max(2.4f, w / 54.f);
  for (float dx = 2.f; dx <= w - 2.f; dx += step) {
    const float env = 0.35f + 0.65f * std::sin(3.1415926f * dx / std::max(1.f, w));
    const float a = (1.5f + rn() * (h * 0.5f - 2.5f)) * env;
    const float op = std::clamp(0.32f + a / std::max(1.f, h), 0.25f, 0.92f);
    c.dl->AddLine(c.p(x + dx, y + h * 0.5f - a), c.p(x + dx, y + h * 0.5f + a), theme::withAlpha(col, op),
                  std::max(1.0f, c.s(1.2f)));
  }
}

// The envelope picture: attack / decay / hold / release with a grid, filled under the curve.
void envPicture(const Ctx& c, int e, float x, float y, float w, float h) {
  const float a = 0.04f + 0.85f * valf(c, envP(e, E_Attack));
  const float d = 0.06f + 1.15f * valf(c, envP(e, E_Decay));
  const float s = std::clamp(valf(c, envP(e, E_Sustain)), 0.f, 1.f);
  const float r = 0.06f + 1.15f * valf(c, envP(e, E_Release));
  const float hold = 0.35f, tot = a + d + hold + r;
  auto X = [&](float t) { return x + (t / tot) * w; };
  const float top = y, bot = y + h, sy = bot - (bot - top) * s;
  for (int i = 1; i < 4; ++i) {
    const float gx = x + w * (i * 0.25f);
    vline(c, gx, y, bot, theme::withAlpha(c.P.paper, c.P.dark ? 0.06f : 0.10f));
  }
  lineH(c, x, x + w, bot - 0.5f, theme::withAlpha(c.P.paper, c.P.dark ? 0.12f : 0.20f));
  std::vector<ImVec2> pts;
  pts.push_back(c.p(X(0), bot));
  pts.push_back(c.p(X(a), top));
  for (int j = 1; j <= 16; ++j) {
    const float u = j / 16.f;
    pts.push_back(c.p(X(a + d * u), top + (sy - top) * (1.f - std::exp(-u * 4.f)) / (1.f - std::exp(-4.f))));
  }
  pts.push_back(c.p(X(a + d + hold), sy));
  for (int j = 1; j <= 16; ++j) {
    const float u = j / 16.f;
    pts.push_back(c.p(X(a + d + hold + r * u), sy + (bot - sy) * (1.f - std::exp(-u * 4.f)) / (1.f - std::exp(-4.f))));
  }
  fillUnder(c, pts, c.p(0, bot).y, c.P.accent, 0.18f, 0.0f, c.p(0, top).y);
  c.dl->AddPolyline(pts.data(), static_cast<int>(pts.size()), c.P.accent, 0, std::max(1.4f, c.s(1.7f)));
  const ImVec2 ns[3] = {c.p(X(a), top), c.p(X(a + d), sy), c.p(X(a + d + hold), sy)};
  for (const ImVec2& np : ns) {
    c.dl->AddCircleFilled(np, c.s(2.6f), c.P.well, 10);
    c.dl->AddCircle(np, c.s(2.6f), c.P.accent, 10, std::max(1.1f, c.s(1.3f)));
  }
}

// ================================================================== the module cards
void oscDisplay(Ctx& c, int o, float x, float y, float w, float h) {
  const bool on = val(c, oscP(o, O_Enable)) >= 0.5;
  const bool tbl = layerUsesTable(c, o);
  sgWell(c, x, y, w, h, 3.0f);
  c.dl->PushClipRect(c.p(x + 1.f, y + 1.f), c.p(x + w - 1.f, y + h - 1.f), true);
  if (tbl) {
    if (tableFramesCount(c, o) > 1) drawLayerTable3D(c, o, x, y, w, h, false);
    else drawLayerCycle(c, o, x + 8.f, y + 10.f, w - 16.f, h - 20.f, on ? c.P.accent : c.P.textFaint, true, true);
  } else {
    drawLayerSample(c, o, x, y, w, h, true);
  }
  c.dl->PopClipRect();
  ImGui::SetCursorScreenPos(c.p(x, y));
  ImGui::InvisibleButton("##disp", c.F.sz(w, h));
  if (tbl && ImGui::IsItemActive() && ImGui::IsMouseDragging(0, 1.f)) {
    const float u = (ImGui::GetIO().MousePos.x - c.p(x + 8.f, 0).x) / c.s(w - 16.f);
    setv(c, oscP(o, O_WtPos), std::clamp(static_cast<double>(u), 0.0, 1.0), true);
  }
  if (ImGui::IsItemHovered() && ImGui::IsMouseDoubleClicked(0)) {
    c.u.wtOsc = o;
    openView(c.u, tbl ? VTable : VLayer);
  }
}

void s2OscCard(Ctx& c, int o, float x, float y, float w, float h) {
  ImGui::PushID(o + 9200);
  const bool on = val(c, oscP(o, O_Enable)) >= 0.5;
  const int type = vali(c, oscP(o, O_Type));
  sgCard(c, x, y, w, h, false);
  char head[16];
  std::snprintf(head, sizeof head, "OSC %c", 'A' + o);
  {
    const std::vector<int> moreKs = {oscP(o, O_PitchTrack), oscP(o, O_PitchMode), oscP(o, O_UniStack), oscP(o, O_UniWidth),
                                     oscP(o, O_UniSpan), oscP(o, O_UniRange), oscP(o, O_UniRotate), oscP(o, O_UniRandStart),
                                     oscP(o, O_UniWtPos), oscP(o, O_Smooth), oscP(o, O_PhaseMemory), oscP(o, O_Warp1Var),
                                     oscP(o, O_Warp2Var), routeP(RtA + o, R_Dest), routeP(RtA + o, R_Balance)};
    s2CardHead(c, oscP(o, O_Enable), head, x, y, w, moreKs, [&c, oo = o] {
      if (ImGui::MenuItem(i18n::tr("All settings (every control)..."))) {
        c.u.layer = oo;
        c.u.lastStageLayer = oo;
        c.u.stageSrc = oo;
        setFullView(c, true);
      }
      if (ImGui::MenuItem(i18n::tr("Wavetable / sample editor..."))) c.u.wtOsc = oo, openView(c.u, VTable);
    });
    // the oscillator type, as dark text on the light header band
    s2LightChoice(c, oscP(o, O_Type), x + 72.f, y + 5.f, w - 128.f, 19.f);
  }
  // dark body: source, OCT/SEM/FIN/CRS, the wave display
  {
    const std::string sn = layerSourceName(c, o);
    sgChoiceField(c, -1, x + 8.f, y + 30.f, w - 56.f, 18.f, nullptr, false, sn.c_str(), [&] { tableMenuPublic(c, o); });
    stepArrows(c, oscP(o, O_Table), x + w - 46.f, y + 31.f);
  }
  {
    const float fx[4] = {x + 8.f, x + 76.f, x + 144.f, x + 212.f};
    sgVField(c, oscP(o, O_Octave), fx[0], y + 52.f, 62.f, 18.f, "OCT");
    sgVField(c, oscP(o, O_Semi), fx[1], y + 52.f, 62.f, 18.f, "SEM");
    sgVField(c, oscP(o, O_Fine), fx[2], y + 52.f, 62.f, 18.f, "FIN");
    sgVField(c, oscP(o, O_Coarse), fx[3], y + 52.f, 62.f, 18.f, "CRS");
  }
  oscDisplay(c, o, x + 8.f, y + 76.f, w - 16.f, 130.f);

  // light strip: voices/phase/random, the four knobs, PAN/LEVEL, the warp fields
  s2Band(c, x + 1.0f, y + 212.0f, w - 2.0f, h - 213.0f, false);
  sgVField(c, oscP(o, O_Unison), x + 8.f, y + 217.f, 82.f, 18.f, "VOICES");
  sgVField(c, oscP(o, O_Phase), x + 96.f, y + 217.f, 82.f, 18.f, "PHI");
  sgVField(c, oscP(o, O_RandPhase), x + 184.f, y + 217.f, 92.f, 18.f, "RAND");
  {
    const float ky = y + 240.f;
    const char* posLabel = "WT POS";
    int kPos = oscP(o, O_WtPos);
    if (type == OscGranular || type == OscSpectral) {
      kPos = oscP(o, O_Position);
      posLabel = "POS";
    } else if (type == OscSample || type == OscMultisample) {
      kPos = oscP(o, O_Start);
      posLabel = "START";
    }
    sgKnob(c, kPos, x + 8.f + 24.f, ky, 26.f, 44.f, posLabel, false, !on, false, false, true);
    sgKnob(c, oscP(o, O_Unison), x + 8.f + 72.f, ky, 26.f, 44.f, "UNISON", false, !on, false, false, true);
    sgKnob(c, oscP(o, O_UniDetune), x + 8.f + 120.f, ky, 26.f, 44.f, "DETUNE", false, !on, false, false, true);
    sgKnob(c, oscP(o, O_UniBlend), x + 8.f + 168.f, ky, 26.f, 44.f, "BLEND", false, !on, false, false, true);
    sgKnob(c, oscP(o, O_Pan), x + w - 28.f, y + 236.f, 26.f, 44.f, "PAN", true, !on, false, false, true);
    sgKnob(c, oscP(o, O_Level), x + w - 28.f, y + 286.f, 26.f, 44.f, "LEVEL", false, !on, false, false, true);
  }
  {
    sgChoiceField(c, oscP(o, O_Warp1Mode), x + 8.f, y + 284.f, 108.f, 18.f, nullptr, false,
                  morphDisplayName(vali(c, oscP(o, O_Warp1Mode))).c_str());
    sgChoiceField(c, oscP(o, O_Warp2Mode), x + 120.f, y + 284.f, 108.f, 18.f, nullptr, false,
                  morphDisplayName(vali(c, oscP(o, O_Warp2Mode))).c_str());
    sgVField(c, oscP(o, O_Warp1), x + 8.f, y + 308.f, 108.f, 18.f, "WARP 1");
    sgVField(c, oscP(o, O_Warp2), x + 120.f, y + 308.f, 108.f, 18.f, "WARP 2");
  }
  ImGui::PopID();
}

void s2SubCard(Ctx& c, float x, float y, float w, float h) {
  ImGui::PushID("s2sub");
  const bool on = val(c, subP(S_Enable)) >= 0.5;
  sgCard(c, x, y, w, h, false);
  {
    const std::vector<int> moreKs = {subP(S_PitchTrack), subP(S_Phase), subP(S_ContPhase), routeP(RtSub, R_Dest),
                                     routeP(RtSub, R_Balance)};
    s2CardHead(c, subP(S_Enable), "SUB", x, y, w);
    moreButton(c, "submore", x + w - 24.f, y + 33.f, moreKs, [&c] {
      if (ImGui::MenuItem(i18n::tr("All settings (SUB)..."))) c.u.stageSrc = 3, setFullView(c, true);
      if (ImGui::MenuItem(i18n::tr("SUB and NOISE page..."))) c.u.large = true, openView(c.u, VRootTex);
    }, "More settings");
  }
  sgVField(c, subP(S_Octave), x + 6.f, y + 32.f, w - 30.f, 18.f, "OCT");
  sgVField(c, subP(S_Coarse), x + 6.f, y + 54.f, w - 12.f, 18.f, "CRS");
  {
    const int cur = vali(c, subP(S_Shape));
    const float cw = (w - 12.f - 3.f) * 0.5f, chh = 32.f;
    for (int i = 0; i < SubShapeCount; ++i) {
      const float bx = x + 6.f + (i % 2) * (cw + 3.f);
      const float by = y + 80.f + (i / 2) * (chh + 3.f);
      ImGui::PushID(i + 20);
      ImGui::SetCursorScreenPos(c.p(bx, by));
      const bool hit = ImGui::InvisibleButton("##sh", c.F.sz(cw, chh));
      const bool hv = ImGui::IsItemHovered();
      if (cur == i) sgOnBox(c, bx, by, cw, chh, 2.5f);
      else sgFieldBox(c, bx, by, cw, chh, hv, 2.5f);
      waveShape(c, i, bx + 4.f, by + 7.f, cw - 8.f, chh - 14.f, (cur == i || hv) ? c.P.hot : (on ? c.P.text : c.P.textFaint));
      if (hit) setv(c, subP(S_Shape), i);
      ImGui::PopID();
    }
  }
  s2Band(c, x + 1.0f, y + 212.0f, w - 2.0f, h - 213.0f, false);
  sgKnob(c, subP(S_Pan), x + w * 0.5f, y + 218.f, 26.f, w - 8.f, "PAN", true, !on, false, false, true);
  sgKnob(c, subP(S_Level), x + w * 0.5f, y + 268.f, 26.f, w - 8.f, "LEVEL", false, !on, false, false, true);
  sgChoiceField(c, routeP(RtSub, R_Dest), x + 6.f, y + 322.f, w - 12.f, 18.f, nullptr, false);
  ImGui::PopID();
}

void s2NoiseCard(Ctx& c, float x, float y, float w, float h) {
  ImGui::PushID("s2noise");
  const bool on = val(c, noiseP(N_Enable)) >= 0.5;
  const int nt = vali(c, noiseP(N_Type));
  sgCard(c, x, y, w, h, false);
  {
    const std::vector<int> moreKs = {noiseP(N_PitchTrack), noiseP(N_Fine), noiseP(N_Phase), noiseP(N_RandPhase),
                                     noiseP(N_OneShot), routeP(RtNoise, R_Dest), routeP(RtNoise, R_Balance)};
    s2CardHead(c, noiseP(N_Enable), "NOISE", x, y, w);
    moreButton(c, "noisemore", x + w - 24.f, y + 33.f, moreKs, [&c] {
      if (ImGui::MenuItem(i18n::tr("All settings (NOISE)..."))) c.u.stageSrc = 4, setFullView(c, true);
      if (ImGui::MenuItem(i18n::tr("SUB and NOISE page..."))) c.u.large = true, openView(c.u, VRootTex);
    }, "More settings");
  }
  {
    const auto& names = noiseNames();
    std::string shown = nt == 0 ? (c.m.noiseFile.empty() ? "File" : refStem(c.m, c.m.noiseFile))
                                : (nt > 0 && nt < static_cast<int>(names.size()) ? names[static_cast<size_t>(nt)] : "Noise");
    sgChoiceField(c, noiseP(N_Type), x + 6.f, y + 32.f, w - 30.f, 18.f, nullptr, false, shown.c_str());
  }
  {
    const float vy = y + 54.f, vh = 100.f;
    sgWell(c, x + 6.f, vy, w - 12.f, vh, 3.0f);
    noiseBars(c, x + 8.f, vy + 4.f, w - 16.f, vh - 8.f, on ? c.P.accent : c.P.textFaint, valf(c, noiseP(N_Color)));
  }
  s2Band(c, x + 1.0f, y + 212.0f, w - 2.0f, h - 213.0f, false);
  sgKnob(c, noiseP(N_Pan), x + 30.f, y + 218.f, 24.f, 44.f, "PAN", true, !on, false, false, true);
  sgKnob(c, noiseP(N_Level), x + 72.f, y + 218.f, 24.f, 44.f, "LEVEL", false, !on, false, false, true);
  sgVField(c, noiseP(N_Color), x + 6.f, y + 264.f, w - 12.f, 18.f, "COLOUR");
  sgVField(c, noiseP(N_Pitch), x + 6.f, y + 286.f, w - 12.f, 18.f, "PITCH");
  sgChoiceField(c, routeP(RtNoise, R_Dest), x + 6.f, y + 308.f, w - 12.f, 18.f, nullptr, false);
  ImGui::PopID();
}

void s2FilterCard(Ctx& c, int f, float x, float y, float w, float h) {
  ImGui::PushID(f + 9300);
  const bool on = val(c, filtP(f, F_Enable)) >= 0.5;
  sgCard(c, x, y, w, h, false);
  char head[16];
  std::snprintf(head, sizeof head, "FILTER %d", f + 1);
  {
    const std::vector<int> moreKs = {filtP(f, F_KeyTrack), filtP(f, F_X), filtP(f, F_Y),
                                     routeP(f == 0 ? RtF1 : RtF2, R_Dest), routeP(f == 0 ? RtF1 : RtF2, R_Balance),
                                     routeP(f == 0 ? RtF1 : RtF2, R_Bus1), routeP(f == 0 ? RtF1 : RtF2, R_Bus2)};
    s2CardHead(c, filtP(f, F_Enable), head, x, y, w);
    moreButton(c, "filtmore", x + w - 24.f, y + 33.f, moreKs, [&c] {
      if (ImGui::MenuItem(i18n::tr("Filters page..."))) c.u.large = true, openView(c.u, VFilters);
      if (ImGui::MenuItem(i18n::tr("Routing & sends..."))) openView(c.u, VRouting);
    }, "More settings");
  }
  sgChoiceField(c, filtP(f, F_Type), x + 4.f, y + 32.f, w - 30.f, 18.f, nullptr, false,
                filterDisplayName(vali(c, filtP(f, F_Type))).c_str());
  {
    const float cy = y + 54.f, chh = 56.f;
    sgWell(c, x + 4.f, cy, w - 8.f, chh, 3.0f);
    filterCurve(c, f, x + 8.f, cy + 4.f, w - 16.f, chh - 8.f, false);
  }
  sgVField(c, filtP(f, F_Stereo), x + 4.f, y + 118.f, w - 8.f, 18.f, "PAN");
  sgChoiceField(c, routeP(f == 0 ? RtF1 : RtF2, R_Dest), x + 4.f, y + 140.f, w - 8.f, 18.f, nullptr, false);
  s2Band(c, x + 1.0f, y + 212.0f, w - 2.0f, h - 213.0f, false);
  {
    const float half = (w - 12.f) * 0.5f;
    const char* l1[2] = {"CUTOFF", "RES"};
    const int k1[2] = {filtP(f, F_Freq), filtP(f, F_Res)};
    const char* l2[2] = {"DRIVE", "BODY"};
    const int k2[2] = {filtP(f, F_Drive), filtP(f, F_Var)};
    const char* l3[2] = {"MIX", "LEVEL"};
    const int k3[2] = {filtP(f, F_Wet), filtP(f, F_Level)};
    for (int i = 0; i < 2; ++i) {
      const float cx = x + 6.f + half * (i + 0.5f);
      sgKnob(c, k1[i], cx, y + 216.f, 22.f, half, l1[i], false, !on, false, false, true);
      sgKnob(c, k2[i], cx, y + 258.f, 22.f, half, l2[i], false, !on, false, false, true);
      sgKnob(c, k3[i], cx, y + 300.f, 22.f, half, l3[i], false, !on, false, false, true);
    }
  }
  ImGui::PopID();
}

// ================================================================== band 2: macros, envelope, LFO, VELO / NOTE
void s2Macros(Ctx& c, float x, float y, float w, float h) {
  ImGui::PushID("s2macros");
  sgCard(c, x, y, w, h, false);
  s2PanelHead(c, "macmore", "MACROS", x, y, w, {}, [&c] {
    if (ImGui::MenuItem(i18n::tr("Modulation matrix..."))) openView(c.u, VLinks);
    if (ImGui::MenuItem(i18n::tr("Routing & sends..."))) openView(c.u, VRouting);
    if (ImGui::MenuItem(i18n::tr("Key & touch..."))) openView(c.u, VKeys);
  });
  for (int j = 0; j < kMacros; ++j) {
    ImGui::PushID(j + 40);
    const int col = j / 4, row = j % 4;
    const float cellW = (w - 8.f) * 0.5f;
    const float cx = x + 4.f + cellW * (col + 0.5f) - 8.f;
    const float cy = y + 34.f + row * 52.f;
    const std::string nm = c.m.macroName[static_cast<size_t>(j)].empty() ? ("MACRO " + std::to_string(j + 1))
                                                                         : c.m.macroName[static_cast<size_t>(j)];
    sgKnob(c, macroP(j), cx, cy, 22.f, cellW - 14.f, nm.c_str(), false, false, false, false);
    // the macro's number, in a small dark box at the knob's right (as Serum 2)
    char nb[8];
    std::snprintf(nb, sizeof nb, "%d", j + 1);
    const float bx = cx + 26.f, by = cy + 2.f;
    c.dl->AddRectFilled(c.p(bx, by), c.p(bx + 18.f, by + 16.f), S2_TAB_BG, c.s(3.0f));
    c.dl->AddRect(c.p(bx, by), c.p(bx + 18.f, by + 16.f), S2_TAB_LINE, c.s(3.0f), 0, 1.0f);
    textC(c, bx + 9.f, by + 3.f, nb, c.P.textDim, sgPx(10.0f), true);
    ImGui::SetCursorScreenPos(c.p(cx - cellW * 0.5f + 4.f, cy + 30.f));
    if (ImGui::InvisibleButton("##ml", c.F.sz(cellW - 8.f, 14.f))) {
      const int src = SrcMacro1 + j;
      c.u.linkSrc = (c.u.linkSrc == src) ? -1 : src;
    }
    if (ImGui::BeginDragDropSource(ImGuiDragDropFlags_SourceNoPreviewTooltip)) {
      const int src = SrcMacro1 + j;
      ImGui::SetDragDropPayload("PLASMA_SRC", &src, sizeof(int));
      const ImVec2 m = ImGui::GetIO().MousePos;
      ImGui::GetForegroundDrawList()->AddCircleFilled(m, c.s(4.f), c.P.mod);
      ImGui::EndDragDropSource();
    }
    macroRenamePopup(c, j);
    ImGui::PopID();
  }
  ImGui::PopID();
}

void s2EnvPanel(Ctx& c, float x, float y, float w, float h) {
  ImGui::PushID("s2env");
  const int e = std::clamp(c.u.envTab, 0, kEnvs - 1);
  sgCard(c, x, y, w, h, false);
  {
    const float tw = (w - 4.f) / 4.f;
    for (int i = 0; i < kEnvs; ++i) {
      const bool sel = e == i;
      const float bx = x + 2.f + tw * i;
      ImGui::PushID(i + 60);
      ImGui::SetCursorScreenPos(c.p(bx, y + 2.f));
      const bool hit = ImGui::InvisibleButton("##et", c.F.sz(tw - 2.f, 22.f));
      const bool hv = ImGui::IsItemHovered();
      char lb[16];
      std::snprintf(lb, sizeof lb, "ENV %d", i + 1);
      s2Tab(c, bx, y + 2.f, tw - 2.f, 22.f, lb, sel, hv);
      if (hit) c.u.envTab = i;
      if (hv && ImGui::IsMouseDoubleClicked(0)) c.u.envTab = i, openView(c.u, VEnv);
      ImGui::PopID();
    }
    const std::vector<int> moreKs = {envP(e, E_CurveA), envP(e, E_CurveD), envP(e, E_CurveR), envP(e, E_Start),
                                     envP(e, E_End), envP(e, E_Bpm), envP(e, E_Steal), envP(e, E_LegatoInv)};
    moreButton(c, "envmore", x + w - 22.f, y + 4.f, moreKs, [&c, ee = e] {
      if (ImGui::MenuItem(i18n::tr("Envelope editor..."))) c.u.envTab = ee, openView(c.u, VEnv);
    }, "More envelope settings");
  }
  {
    const float gy = y + 30.f, gh = 132.f;
    sgWell(c, x + 2.f, gy, w - 4.f, gh, 3.0f);
    c.dl->PushClipRect(c.p(x + 3.f, gy + 1.f), c.p(x + w - 3.f, gy + gh - 1.f), true);
    envPicture(c, e, x + 10.f, gy + 8.f, w - 20.f, gh - 40.f);
    c.dl->PopClipRect();
    // the five values, cyan, on the graph's bottom edge
    const int ks[5] = {E_Attack, E_Hold, E_Decay, E_Sustain, E_Release};
    const float cw = (w - 64.f) / 5.f;
    for (int i = 0; i < 5; ++i) {
      const float cx = x + 8.f + cw * (i + 0.5f);
      const std::string s = fit(c, ptext(c, envP(e, ks[i])), cw - 4.f, sgPx(11.0f));
      textC(c, cx, gy + gh - 22.f, s.c_str(), c.P.hotText, sgPx(11.0f), false);
    }
    ImGui::SetCursorScreenPos(c.p(x + 3.f, gy));
    ImGui::InvisibleButton("##eg", c.F.sz(w - 6.f, gh));
    if (ImGui::IsItemHovered() && ImGui::IsMouseDoubleClicked(0)) openView(c.u, VEnv);
  }
  {
    const int ks[5] = {envP(e, E_Attack), envP(e, E_Hold), envP(e, E_Decay), envP(e, E_Sustain), envP(e, E_Release)};
    const char* ls[5] = {"ATK", "HOLD", "DEC", "SUS", "REL"};
    const float cw = (w - 64.f) / 5.f;
    for (int i = 0; i < 5; ++i) {
      const float cx = x + 8.f + cw * (i + 0.5f);
      sgKnob(c, ks[i], cx, y + 170.f, 30.f, cw - 2.f, ls[i], false, false, false, false);
    }
    // BPM / MS: the envelope's times in beats or in milliseconds
    const int sel = val(c, envP(e, E_Bpm)) >= 0.5 ? 0 : 1;
    const int hit = sgSeg(c, "envbpm", x + w - 54.f, y + 178.f, 48.f, 17.f, {"BPM", "MS"}, sel, 10.0f);
    if (hit >= 0 && hit != sel) setv(c, envP(e, E_Bpm), hit == 0 ? 1 : 0);
  }
  ImGui::PopID();
}

void s2LfoPanel(Ctx& c, float x, float y, float w, float h) {
  ImGui::PushID("s2lfo");
  const int l = std::clamp(c.u.lfoTab, 0, kLfos - 1);
  sgCard(c, x, y, w, h, false);
  {
    const float tw = (w - 4.f) / 10.f;
    for (int i = 0; i < kLfos; ++i) {
      const bool sel = l == i;
      const float bx = x + 2.f + tw * i;
      ImGui::PushID(i + 80);
      ImGui::SetCursorScreenPos(c.p(bx, y + 2.f));
      const bool hit = ImGui::InvisibleButton("##lt", c.F.sz(tw - 2.f, 22.f));
      const bool hv = ImGui::IsItemHovered();
      char lb[8];
      std::snprintf(lb, sizeof lb, "%d", i + 1);
      s2Tab(c, bx, y + 2.f, tw - 2.f, 22.f, lb, sel, hv);
      if (hit) c.u.lfoTab = i;
      if (hv && ImGui::IsMouseDoubleClicked(0)) c.u.lfoTab = i, openView(c.u, VLfo);
      ImGui::PopID();
    }
    const std::vector<int> moreKs = {lfoP(l, L_Bpm), lfoP(l, L_Anchor), lfoP(l, L_Dot), lfoP(l, L_Trip), lfoP(l, L_GridX),
                                     lfoP(l, L_GridY), lfoP(l, L_Mono), lfoP(l, L_Dir), lfoP(l, L_Rate10x), lfoP(l, L_Swing),
                                     lfoP(l, L_PhaseSnap), lfoP(l, L_Shape)};
    moreButton(c, "lfomore", x + w - 22.f, y + 4.f, moreKs, [&c, ll = l] {
      if (ImGui::MenuItem(i18n::tr("LFO editor..."))) c.u.lfoTab = ll, openView(c.u, VLfo);
    }, "More LFO settings");
  }
  {
    const float gy = y + 30.f, gh = 134.f;
    sgWell(c, x + 2.f, gy, w - 4.f, gh, 3.0f);
    c.dl->PushClipRect(c.p(x + 3.f, gy + 1.f), c.p(x + w - 3.f, gy + gh - 1.f), true);
    lfoMini(c, l, x + 10.f, gy + 8.f, w - 20.f, gh - 16.f);
    c.dl->PopClipRect();
    ImGui::SetCursorScreenPos(c.p(x + 3.f, gy));
    ImGui::InvisibleButton("##lg", c.F.sz(w - 6.f, gh));
    if (ImGui::IsItemHovered() && ImGui::IsMouseDoubleClicked(0)) openView(c.u, VLfo);
  }
  {
    const float fw = (w - 12.f) / 3.f;
    sgChoiceField(c, lfoP(l, L_Type), x + 4.f, y + 170.f, fw, 18.f, nullptr, false);
    sgChoiceField(c, lfoP(l, L_Mode), x + 8.f + fw, y + 170.f, fw, 18.f, nullptr, false);
    sgChoiceField(c, lfoP(l, L_Dir), x + 12.f + fw * 2.f, y + 170.f, fw, 18.f, nullptr, false);
  }
  {
    const int ks[5] = {lfoP(l, L_Rate), lfoP(l, L_Rise), lfoP(l, L_Delay), lfoP(l, L_Smooth), lfoP(l, L_Phase)};
    const char* ls[5] = {"RATE", "RISE", "DELAY", "SMOOTH", "PHASE"};
    const float cw = (w - 16.f) / 5.f;
    for (int i = 0; i < 5; ++i) {
      const float cx = x + 8.f + cw * (i + 0.5f);
      sgKnob(c, ks[i], cx, y + 196.f, 28.f, cw - 2.f, ls[i], false, false, false, false);
    }
  }
  ImGui::PopID();
}

void s2VeloNote(Ctx& c, float x, float y, float w, float h) {
  ImGui::PushID("s2vn");
  sgCard(c, x, y, w, h, false);
  const int tab = std::clamp(c.u.noteTab, 0, 1);
  {
    const float tw = (w - 4.f) / 2.f;
    for (int i = 0; i < 2; ++i) {
      const bool sel = tab == i;
      const float bx = x + 2.f + tw * i;
      ImGui::PushID(i + 90);
      ImGui::SetCursorScreenPos(c.p(bx, y + 2.f));
      const bool hit = ImGui::InvisibleButton("##vt", c.F.sz(tw - 2.f, 22.f));
      const bool hv = ImGui::IsItemHovered();
      s2Tab(c, bx, y + 2.f, tw - 2.f, 22.f, i == 0 ? "VELO" : "NOTE", sel, hv);
      if (hit) c.u.noteTab = i;
      ImGui::PopID();
    }
  }
  {
    const float gy = y + 30.f, gh = h - 36.f;
    sgWell(c, x + 4.f, gy, w - 8.f, gh, 3.0f);
    const ImU32 col = c.P.accent;
    std::vector<ImVec2> pts;
    for (int j = 0; j <= 24; ++j) {
      const float u = j / 24.f;
      const float v = tab == 0 ? std::pow(u, 0.7f) : u;
      pts.push_back(c.p(x + 10.f + u * (w - 20.f), gy + gh - 10.f - v * (gh - 20.f)));
    }
    fillUnder(c, pts, c.p(0, gy + gh).y, col, 0.14f, 0.0f, c.p(0, gy).y);
    c.dl->AddPolyline(pts.data(), static_cast<int>(pts.size()), col, 0, std::max(1.4f, c.s(1.7f)));
    for (int j = 0; j <= 4; ++j) {
      const float u = j / 4.f;
      const float v = tab == 0 ? std::pow(u, 0.7f) : u;
      const ImVec2 dp = c.p(x + 10.f + u * (w - 20.f), gy + gh - 10.f - v * (gh - 20.f));
      c.dl->AddCircleFilled(dp, c.s(2.6f), c.P.well, 10);
      c.dl->AddCircle(dp, c.s(2.6f), col, 10, std::max(1.0f, c.s(1.2f)));
    }
    ImGui::SetCursorScreenPos(c.p(x + 4.f, gy));
    ImGui::InvisibleButton("##vg", c.F.sz(w - 8.f, gh));
    if (ImGui::IsItemHovered() && ImGui::IsMouseDoubleClicked(0)) openView(c.u, VKeys);
  }
  ImGui::PopID();
}

// ================================================================== band 3: clip, arp, keyboard, voicing
void s2ClipArp(Ctx& c) {
  ImGui::PushID("s2clip");
  const float y = 666.f, h = 129.f;
  {  // CLIP
    const float x = 2.f, w = 148.f;
    sgCard(c, x, y, w, h, false);
    s2MiniHead(c, "cliphead", G_ClipOn, "CLIP", x, y, w);
    sgVField(c, G_ClipTranspose, x + 6.f, y + 34.f, w - 12.f, 18.f, "TRANSPOSE");
    sgVField(c, G_ClipRate, x + 6.f, y + 58.f, w - 12.f, 18.f, "RATE");
    sgVField(c, G_Swing, x + 6.f, y + 82.f, w - 12.f, 18.f, "SWING");
  }
  {  // ARP
    const float x = 153.f, w = 147.f;
    sgCard(c, x, y, w, h, false);
    s2MiniHead(c, "arphead", G_ArpOn, "ARP", x, y, w);
    {
      sgWell(c, x + 6.f, y + 28.f, w - 12.f, 26.f, 3.0f);
      for (int i = 0; i < 12; ++i) {
        const float sx = x + 10.f + i * 10.4f;
        const bool lit = i < 8 && (i % 2) == 0;
        c.dl->AddRectFilled(c.p(sx, y + 32.f + (i % 4) * 4.f), c.p(sx + 6.f, y + 42.f + (i % 4) * 4.f),
                            lit ? theme::withAlpha(c.P.accent, 0.85f) : c.P.field, c.s(1.5f));
      }
    }
    sgVField(c, G_ArpRate, x + 6.f, y + 60.f, w - 12.f, 18.f, "RATE");
    sgVField(c, G_ArpGate, x + 6.f, y + 82.f, w - 12.f, 18.f, "GATE");
    sgVField(c, G_ArpChance, x + 6.f, y + 104.f, w - 12.f, 18.f, "CHANCE");
  }
  ImGui::PopID();
}

void s2Keyboard(Ctx& c, float x, float y, float w, float h) {
  ImGui::PushID("s2kbd");
  {
    sgVField(c, G_Transpose, x, y + 2.f, 104.f, 18.f, "TRANSPOSE");
    sgChoiceField(c, G_Key, x + 108.f, y + 2.f, 70.f, 18.f, "KEY");
    sgChoiceField(c, G_Scale, x + 182.f, y + 2.f, 130.f, 18.f, "SCALE");
    sgVField(c, G_Swing, x + 316.f, y + 2.f, 100.f, 18.f, "SWING");
    text(c, x + w - 104.f, y + 7.f, "OSC MAPPING", c.P.textDim, sgPx(10.5f), true);
  }
  keyboard(c, x, y + 24.f, w, h - 26.f);
  ImGui::PopID();
}

void s2Voicing(Ctx& c, float x, float y, float w, float h) {
  ImGui::PushID("s2voice");
  sgCard(c, x, y, w, h, false);
  {
    const std::vector<int> moreKs = {G_MpeOn, G_MpeBend, G_MpeYBipolar, G_Amp, G_BendUp, G_BendDown,
                                     G_RndDetune, G_RndPan, G_PortaAlways, G_PortaScaled};
    s2PanelHead(c, "voicemore", "VOICING", x, y, w, moreKs, [&c] {
      if (ImGui::MenuItem(i18n::tr("Voices, glide and bend page..."))) openView(c.u, VVoices);
    });
  }
  {
    const float fw = (w - 20.f) * 0.5f;
    sgCField(c, G_Mono, x + 8.f, y + 32.f, fw, 18.f, "MONO");
    sgVField(c, G_Poly, x + 12.f + fw, y + 32.f, fw, 18.f, "POLY");
    sgCField(c, G_Legato, x + 8.f, y + 56.f, fw, 18.f, "LEGATO");
    sgChoiceField(c, G_Quality, x + 12.f + fw, y + 56.f, fw, 18.f, "QUALITY");
    sgCField(c, G_PortaAlways, x + 8.f, y + 80.f, fw, 18.f, "ALWAYS");
    sgCField(c, G_PortaScaled, x + 12.f + fw, y + 80.f, fw, 18.f, "SCALED");
  }
  {
    const float cw = (w - 16.f) * 0.5f;
    sgKnob(c, G_PortaTime, x + 8.f + cw * 0.5f, y + 116.f, 28.f, cw - 2.f, "PORTAS", false, false, false, false);
    sgKnob(c, G_PortaCurve, x + 8.f + cw * 1.5f, y + 116.f, 28.f, cw - 2.f, "CURVE", true, false, false, false);
  }
  textC(c, x + w * 0.5f, y + 176.f, "GLIDE · MPE · BEND", c.P.textFaint, sgPx(9.5f), true);
  ImGui::PopID();
}

}  // namespace

// ================================================================== the page
void drawSerum2Stage(Ctx& c) {
  const float top = 50.f, cardH = 352.f;
  {  // the module cards, mirrored: FILTER 1/2 | NOISE | OSC C/B/A | SUB (DS Studio layout)
    s2FilterCard(c, 1, 0.f, top, 106.f, cardH);
    s2FilterCard(c, 0, 109.f, top, 106.f, cardH);
    s2NoiseCard(c, 218.f, top, 105.f, cardH);
    for (int o = 0; o < kOscs; ++o) s2OscCard(c, o, 908.f - o * 291.f, top, 288.f, cardH);
    s2SubCard(c, 1199.f, top, 77.f, cardH);
  }
  {  // VELO / NOTE, LFO, envelope, macros, mirrored (VOICING stays at the right)
    s2VeloNote(c, 0.f, 410.f, 160.f, 152.f);
    s2LfoPanel(c, 164.f, 410.f, 554.f, 252.f);
    s2EnvPanel(c, 722.f, 410.f, 376.f, 252.f);
    s2Macros(c, 1102.f, 410.f, 174.f, 252.f);
    s2Voicing(c, 1118.f, 566.f, 160.f, 230.f);
  }
  {  // clip, arp, keyboard (to the window bottom: the old play bar is hidden on this page)
    s2ClipArp(c);
    s2Keyboard(c, 303.f, 666.f, 811.f, 129.f);
  }
}

}  // namespace gl::packs::plasma::ui
