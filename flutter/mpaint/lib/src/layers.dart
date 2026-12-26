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
  });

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
      other.group == group;

  @override
  int get hashCode => Object.hash(id, opacity, visible, blend, tiles, name, clipped, alphaLocked, mask, group);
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
