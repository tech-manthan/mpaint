/// The example brushes that ship with the engine. Numbers match the Rust
/// `BrushPreset` and never change.
enum BrushPreset {
  pencil(0),
  ink(1),
  airbrush(2),
  charcoal(3);

  const BrushPreset(this.id);
  final int id;
}

/// A round brush. Every value is clamped to its range by the engine.
class BrushSettings {
  const BrushSettings({
    this.radius = 4,
    this.hardness = 0.8,
    this.flow = 1,
    this.opacity = 1,
    this.spacing = 0.1,
    this.sizeMin = 0.3,
    this.sizeGamma = 1,
    this.flowMin = 1,
    this.flowGamma = 1,
    this.smoothing = 0.2,
    this.angle = 0,
    this.roundness = 1,
    this.tiltShape = 0,
    this.grain = 0,
    this.grainScale = 1,
  });

  /// Dab radius in canvas pixels at full pressure.
  final double radius;

  /// Edge hardness, 0 soft to 1 hard.
  final double hardness;

  /// Alpha of each dab, 0 to 1.
  final double flow;

  /// Most opacity one stroke can reach.
  final double opacity;

  /// Distance between dabs as a fraction of the dab's diameter.
  final double spacing;

  /// Size at zero pressure as a fraction of [radius]; 1 turns pressure off.
  final double sizeMin;
  final double sizeGamma;

  /// Flow at zero pressure as a fraction of [flow]; 1 turns pressure off.
  final double flowMin;
  final double flowGamma;

  /// Stroke smoothing, 0 to 1.
  final double smoothing;

  /// Tip rotation in radians.
  final double angle;

  /// Tip height over width: 1 is round, small values a flat chisel.
  final double roundness;

  /// How much pen tilt flattens the tip, 0 to 1 (shading with a pencil's side).
  final double tiltShape;

  /// How much paper grain shows in strokes, 0 (none) to 1.
  final double grain;

  /// Size of the grain: canvas pixels per grain texel, 0.5 to 16.
  final double grainScale;

  /// The same values as the engine's presets, as a starting point to edit.
  factory BrushSettings.preset(BrushPreset preset) => switch (preset) {
    BrushPreset.pencil => const BrushSettings(
      radius: 3,
      hardness: 0.8,
      flow: 0.8,
      spacing: 0.12,
      sizeMin: 0.35,
      flowMin: 0.25,
      flowGamma: 1.3,
      smoothing: 0.15,
      tiltShape: 0.6,
      grain: 0.45,
    ),
    BrushPreset.ink => const BrushSettings(
      radius: 6,
      hardness: 1,
      flow: 1,
      spacing: 0.08,
      sizeMin: 0.1,
      sizeGamma: 1.2,
      smoothing: 0.35,
    ),
    BrushPreset.airbrush => const BrushSettings(
      radius: 40,
      hardness: 0,
      flow: 0.06,
      spacing: 0.06,
      sizeMin: 0.8,
      flowMin: 0,
      flowGamma: 1.5,
      smoothing: 0.25,
    ),
    BrushPreset.charcoal => const BrushSettings(
      radius: 14,
      hardness: 0.55,
      flow: 0.55,
      spacing: 0.1,
      sizeMin: 0.5,
      flowMin: 0.15,
      flowGamma: 1.2,
      smoothing: 0.1,
      roundness: 0.7,
      tiltShape: 0.5,
      grain: 0.9,
      grainScale: 1.5,
    ),
  };

  BrushSettings copyWith({
    double? radius,
    double? flow,
    double? sizeMin,
    double? flowMin,
    double? opacity,
    double? hardness,
    double? spacing,
    double? smoothing,
    double? angle,
    double? roundness,
    double? tiltShape,
    double? grain,
    double? grainScale,
  }) => BrushSettings(
    radius: radius ?? this.radius,
    hardness: hardness ?? this.hardness,
    flow: flow ?? this.flow,
    opacity: opacity ?? this.opacity,
    spacing: spacing ?? this.spacing,
    sizeMin: sizeMin ?? this.sizeMin,
    sizeGamma: sizeGamma,
    flowMin: flowMin ?? this.flowMin,
    flowGamma: flowGamma,
    smoothing: smoothing ?? this.smoothing,
    angle: angle ?? this.angle,
    roundness: roundness ?? this.roundness,
    tiltShape: tiltShape ?? this.tiltShape,
    grain: grain ?? this.grain,
    grainScale: grainScale ?? this.grainScale,
  );
}
