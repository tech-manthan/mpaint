import 'package:flutter_test/flutter_test.dart';
import 'package:mpaint/mpaint.dart';

void main() {
  test('pickFrames keeps short lists and thins long ones evenly', () {
    expect(MPaintTimelapse.pickFrames([1, 2, 3]), [1, 2, 3]);
    final many = List.generate(1000, (i) => i);
    final picked = MPaintTimelapse.pickFrames(many, seconds: 2, fps: 10);
    expect(picked.length, 20);
    expect(picked.first, 0);
    expect(picked.last, 999);
    for (var i = 1; i < picked.length; i++) {
      expect(picked[i], greaterThan(picked[i - 1]));
    }
  });
}
