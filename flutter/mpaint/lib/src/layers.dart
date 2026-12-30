import 'dart:ui';

import 'view_transform.dart';

/// Layer blend modes. Numbers match the engine and the file format and
/// never change.
enum MPaintBlendMode {
  normal,
  multiply,
  screen,
  overlay,
  darken,
  lighten,
  colorDodge,
  colorBurn,
  hardLight,
  softLight,
  difference,
  exclusion,
  hue,
  saturation,
  color,
  luminosity,
  add,
  subtract,
  divide,
  linearBurn,
  linearDodge,
  linearLight,
  vividLight,
  pinLight,
  hardMix,
  darkerColor,
  lighterColor;

  static MPaintBlendMode fromId(int id) => id >= 0 && id < values.length ? values[id] : normal;
}

/// One layer as the engine reports it.
class MPaintLayer {
  const MPaintLayer({
    required this.id,
    required this.opacity,
    required this.visible,
    required this.blend,
    required this.tiles,
    this.name = '',
    this.clipped = false,
    this.alphaLocked = false,
    this.mask = false,
    this.group = 0,
    this.strokes = false,
    this.adjust = false,
  });

  /// An adjustment layer: it holds no paint, and changes the colours of
  /// everything below it ([MPaintCanvas.adjustment]).
  final bool adjust;

  /// A stroke layer: its strokes are kept and can be edited after they are
  /// drawn ([MPaintCanvas.editStrokes]).
  final bool strokes;

  /// The layer's name, as the person typed it or a file gave it.
  final String name;

  /// Stable id; never changes when layers move.
  final int id;
  final double opacity;
  final bool visible;
  final MPaintBlendMode blend;

  /// Painted 256 by 256 tiles; 0 for an empty layer.
  final int tiles;

  /// A clipping mask: shown only where the nearest unclipped layer below
  /// has paint, and hidden when that layer is.
  final bool clipped;

  /// Strokes and fills change only paint that is already there.
  final bool alphaLocked;

  /// A layer mask on the layer right below: its paint hides that layer, and
  /// erasing it brings that back. [visible] turns the mask on and off.
  final bool mask;

  /// The group it is in ([MPaintGroup.id]); 0 is none.
  final int group;

  @override
  bool operator ==(Object other) =>
      other is MPaintLayer &&
      other.id == id &&
      other.opacity == opacity &&
      other.visible == visible &&
      other.blend == blend &&
      other.tiles == tiles &&
      other.name == name &&
      other.clipped == clipped &&
      other.alphaLocked == alphaLocked &&
      other.mask == mask &&
      other.group == group &&
      other.strokes == strokes &&
      other.adjust == adjust;

  @override
  int get hashCode =>
      Object.hash(id, opacity, visible, blend, tiles, name, clipped, alphaLocked, mask, group, strokes, adjust);
}

/// A layer group: a named folder of layers. Its visibility and opacity
/// apply to each layer in it; blending passes through.
class MPaintGroup {
  const MPaintGroup({
    required this.id,
    this.name = 'Group',
    this.visible = true,
    this.opacity = 1,
    this.collapsed = false,
  });

  /// Above 0; layers in the group have it as [MPaintLayer.group].
  final int id;
  final String name;
  final bool visible;
  final double opacity;

  /// Shown folded in a layer list.
  final bool collapsed;

  MPaintGroup copyWith({String? name, bool? visible, double? opacity, bool? collapsed}) => MPaintGroup(
    id: id,
    name: name ?? this.name,
    visible: visible ?? this.visible,
    opacity: opacity ?? this.opacity,
    collapsed: collapsed ?? this.collapsed,
  );

  @override
  bool operator ==(Object other) =>
      other is MPaintGroup &&
      other.id == id &&
      other.name == name &&
      other.visible == visible &&
      other.opacity == opacity &&
      other.collapsed == collapsed;

  @override
  int get hashCode => Object.hash(id, name, visible, opacity, collapsed);

  @override
  String toString() => 'MPaintGroup($id, $name, visible: $visible, opacity: $opacity)';
}

/// One stroke of a stroke layer, as [MPaintCanvas.strokeOutlines] gives it:
/// enough to show it and pick it, not to draw it.
class MPaintStrokeOutline {
  const MPaintStrokeOutline({required this.erase, required this.color, required this.radius, required this.points});

  /// An eraser stroke.
  final bool erase;
  final Color color;

  /// The brush radius in canvas pixels.
  final double radius;

  /// Points along the line, in canvas pixels.
  final List<Offset> points;

  /// The area the line covers, with its width.
  Rect get bounds {
    if (points.isEmpty) return Rect.zero;
    var l = points.first.dx, t = points.first.dy, r = l, b = t;
    for (final p in points) {
      l = p.dx < l ? p.dx : l;
      t = p.dy < t ? p.dy : t;
      r = p.dx > r ? p.dx : r;
      b = p.dy > b ? p.dy : b;
    }
    return Rect.fromLTRB(l, t, r, b).inflate(radius);
  }
}

/// A change to some strokes of a stroke layer, for
/// [MPaintCanvas.editStrokes]. [ids] count from the bottom stroke, 0.
class MPaintStrokeEdit {
  const MPaintStrokeEdit._(this.kind, this.ids, [this.p = const []]);

  /// Takes the strokes away.
  const MPaintStrokeEdit.delete(List<int> ids) : this._(0, ids);

  /// Moves, turns and scales the strokes by [m] (canvas to canvas). With
  /// [scaleWidth], line widths scale too.
  MPaintStrokeEdit.transform(List<int> ids, ViewTransform m, {bool scaleWidth = true})
    : this._(1, ids, [m.a, m.b, m.c, m.d, m.tx, m.ty, scaleWidth ? 1 : 0]);

  /// Moves the strokes by [by].
  MPaintStrokeEdit.move(List<int> ids, Offset by) : this._(1, ids, [1, 0, 0, 1, by.dx, by.dy, 0]);

  /// Gives the strokes a new colour.
  MPaintStrokeEdit.recolor(List<int> ids, Color c) : this._(2, ids, [c.r, c.g, c.b, c.a]);

  /// Makes the lines [factor] times as wide.
  MPaintStrokeEdit.resize(List<int> ids, double factor) : this._(3, ids, [factor]);

  /// Sets how see-through the strokes are, 0 to 1.
  MPaintStrokeEdit.opacity(List<int> ids, double opacity) : this._(4, ids, [opacity]);

  /// Pulls the part of stroke [id] near [from] over to [to]; points within
  /// [reach] canvas pixels move, the nearest the most.
  MPaintStrokeEdit.reshape(int id, Offset from, Offset to, double reach)
    : this._(5, [id], [from.dx, from.dy, to.dx, to.dy, reach]);

  /// Evens out wobbles, [amount] 0 to 1.
  MPaintStrokeEdit.smooth(List<int> ids, double amount) : this._(6, ids, [amount]);

  /// Puts the strokes on top of the others, or under them.
  MPaintStrokeEdit.order(List<int> ids, {required bool toFront}) : this._(7, ids, [toFront ? 1 : 0]);

  /// Adds copies of the strokes on top, moved by [by].
  MPaintStrokeEdit.duplicate(List<int> ids, Offset by) : this._(8, ids, [by.dx, by.dy]);

  final int kind;
  final List<int> ids;
  final List<double> p;
}

/// The kinds of adjustment layer. Numbers match the C API.
enum MPaintAdjustKind {
  hueSaturation(1, 'Hue and saturation'),
  brightnessContrast(2, 'Brightness and contrast'),
  levels(3, 'Levels'),
  curves(4, 'Curves'),
  colorBalance(5, 'Colour balance'),
  gradientMap(6, 'Gradient map'),
  invert(7, 'Invert'),
  posterize(8, 'Posterize');

  const MPaintAdjustKind(this.id, this.label);
  final int id;
  final String label;
}

/// An adjustment layer's colour change: its kind and values, in the order
/// the factories take them.
class MPaintAdjustment {
  const MPaintAdjustment(this.kind, this.values);

  final MPaintAdjustKind kind;
  final List<double> values;

  /// [hue] in degrees (-180 to 180), [saturation] and [lightness] -1 to 1.
  factory MPaintAdjustment.hueSaturation({double hue = 0, double saturation = 0, double lightness = 0}) =>
      MPaintAdjustment(MPaintAdjustKind.hueSaturation, [hue, saturation, lightness]);

  /// Both -1 to 1.
  factory MPaintAdjustment.brightnessContrast({double brightness = 0, double contrast = 0}) =>
      MPaintAdjustment(MPaintAdjustKind.brightnessContrast, [brightness, contrast]);

  /// Input black and white points 0 to 1, middle gamma 0.1 to 10.
  factory MPaintAdjustment.levels({double black = 0, double white = 1, double gamma = 1}) =>
      MPaintAdjustment(MPaintAdjustKind.levels, [black, white, gamma]);

  /// A tone curve through (input, output) points, each 0 to 1.
  factory MPaintAdjustment.curves(List<Offset> points) => MPaintAdjustment(MPaintAdjustKind.curves, [
    for (final p in points.take(64)) ...[p.dx, p.dy],
  ]);

  /// Red, green and blue pushes (-1 to 1) for shadows, midtones, highlights.
  factory MPaintAdjustment.colorBalance({
    List<double> shadows = const [0, 0, 0],
    List<double> midtones = const [0, 0, 0],
    List<double> highlights = const [0, 0, 0],
  }) => MPaintAdjustment(MPaintAdjustKind.colorBalance, [...shadows, ...midtones, ...highlights]);

  /// Dark parts take [from], light parts [to].
  factory MPaintAdjustment.gradientMap(Color from, Color to) =>
      MPaintAdjustment(MPaintAdjustKind.gradientMap, [from.r, from.g, from.b, from.a, to.r, to.g, to.b, to.a]);

  factory MPaintAdjustment.invert() => const MPaintAdjustment(MPaintAdjustKind.invert, []);

  /// Each channel kept to [levels] steps (2 to 32).
  factory MPaintAdjustment.posterize(double levels) => MPaintAdjustment(MPaintAdjustKind.posterize, [levels]);

  /// The curve's points, for [MPaintAdjustKind.curves].
  List<Offset> get points => [for (var i = 0; i + 1 < values.length; i += 2) Offset(values[i], values[i + 1])];

  @override
  bool operator ==(Object other) =>
      other is MPaintAdjustment &&
      other.kind == kind &&
      other.values.length == values.length &&
      [for (var i = 0; i < values.length; i++) (other.values[i] - values[i]).abs() < 1e-5].every((v) => v);

  @override
  int get hashCode => Object.hash(kind, values.length);
}
