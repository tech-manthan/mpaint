/// The example brushes that ship with the engine. Numbers match the Rust
/// `BrushPreset` and never change.
enum BrushPreset {
  pencil(0),
  ink(1),
  airbrush(2);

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

  BrushSettings copyWith({double? radius, double? opacity, double? hardness, double? smoothing}) => BrushSettings(
    radius: radius ?? this.radius,
    hardness: hardness ?? this.hardness,
    flow: flow,
    opacity: opacity ?? this.opacity,
    spacing: spacing,
    sizeMin: sizeMin,
    sizeGamma: sizeGamma,
    flowMin: flowMin,
    flowGamma: flowGamma,
    smoothing: smoothing ?? this.smoothing,
  );
}
