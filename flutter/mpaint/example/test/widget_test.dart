import 'package:flutter_test/flutter_test.dart';
import 'package:mpaint_demo/main.dart';

void main() {
  testWidgets('shows a message when the engine library is missing', (tester) async {
    await tester.pumpWidget(const DemoApp());
    expect(find.textContaining('could not start'), findsOneWidget);
  });
}
