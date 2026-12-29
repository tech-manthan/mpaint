import 'package:flutter_test/flutter_test.dart';
import 'package:mpaint/mpaint.dart';

void main() {
  test('brush settings round trip through JSON and survive bad values', () {
    final b = BrushSettings.preset(BrushPreset.watercolour).copyWith(radius: 2500, hueJitter: 0.2, speedSize: 0.5);
    final back = BrushSettings.fromJson(b.toJson());
    expect(back.toJson(), b.toJson());
    final bad = BrushSettings.fromJson({'radius': 'big', 'count': 99, 'flow': double.nan});
    expect(bad.radius, const BrushSettings().radius);
    expect(bad.count, 16);
    expect(bad.flow, const BrushSettings().flow);
  });
}
