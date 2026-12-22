// MPaint demo: the test build from the architecture plan. A bare canvas, three
// brushes, two-finger move and zoom, and the engine's own timing on screen.
import 'dart:async';

import 'package:material_ui/material_ui.dart';
import 'package:mpaint/mpaint.dart';

void main() => runApp(const DemoApp());

class DemoApp extends StatelessWidget {
  const DemoApp({super.key});

  @override
  Widget build(BuildContext context) => MaterialApp(
    title: 'MPaint demo',
    debugShowCheckedModeBanner: false,
    theme: ThemeData(colorSchemeSeed: Colors.deepOrange, brightness: Brightness.dark),
    home: const PaintPage(),
  );
}

class PaintPage extends StatefulWidget {
  const PaintPage({super.key});

  @override
  State<PaintPage> createState() => _PaintPageState();
}

class _PaintPageState extends State<PaintPage> {
  MPaintEngine? _engine;
  MPaintCanvas? _canvas;
  String? _error;
  BrushPreset _preset = BrushPreset.pencil;
  Color _color = const Color(0xFF1B1B1F);
  bool _penOnly = false;
  bool _eraser = false;
  Timer? _statsTimer;
  MPaintStats? _stats;
  final _viewKey = GlobalKey<MPaintCanvasViewState>();

  static const _colors = [
    Color(0xFF1B1B1F),
    Color(0xFFD62839),
    Color(0xFF1E6FD9),
    Color(0xFF2A9D5C),
    Color(0xFFF4A259),
    Color(0xFFFFFFFF),
  ];

  @override
  void initState() {
    super.initState();
    try {
      final engine = MPaintEngine.init();
      final canvas = engine.newCanvas(width: 2048, height: 2048);
      canvas.setBrushPreset(_preset);
      canvas.color = _color;
      _engine = engine;
      _canvas = canvas;
      _statsTimer = Timer.periodic(const Duration(milliseconds: 500), (_) {
        if (mounted) setState(() => _stats = _canvas?.stats);
      });
    } on Object catch (e) {
      _error = e.toString();
    }
  }

  @override
  void dispose() {
    _statsTimer?.cancel();
    _canvas?.dispose();
    _engine?.dispose();
    super.dispose();
  }

  void _pick(BrushPreset p) {
    setState(() => _preset = p);
    _canvas?.setBrushPreset(p);
  }

  void _pickColor(Color c) {
    setState(() => _color = c);
    _canvas?.color = c;
  }

  @override
  Widget build(BuildContext context) {
    final canvas = _canvas;
    if (canvas == null) {
      return Scaffold(body: Center(child: Text('The engine could not start.\n${_error ?? ''}')));
    }
    return Scaffold(
      body: Stack(
        children: [
          Positioned.fill(
            child: MPaintCanvasView(key: _viewKey, canvas: canvas, penOnly: _penOnly, eraser: _eraser),
          ),
          Positioned(
            left: 12,
            right: 12,
            top: MediaQuery.paddingOf(context).top + 8,
            child: _Toolbar(
              preset: _preset,
              onPreset: _pick,
              colors: _colors,
              color: _color,
              onColor: _pickColor,
              penOnly: _penOnly,
              onPenOnly: (v) => setState(() => _penOnly = v),
              eraser: _eraser,
              onEraser: (v) => setState(() => _eraser = v),
              onUndo: canvas.undo,
              onRedo: canvas.redo,
              canUndo: _stats?.canUndo ?? false,
              canRedo: _stats?.canRedo ?? false,
              onClear: canvas.clearLayer,
              onFit: () => _viewKey.currentState?.fit(),
            ),
          ),
          Positioned(left: 12, bottom: MediaQuery.paddingOf(context).bottom + 8, child: _StatsLabel(_stats, _engine)),
        ],
      ),
    );
  }
}

class _Toolbar extends StatelessWidget {
  const _Toolbar({
    required this.preset,
    required this.onPreset,
    required this.colors,
    required this.color,
    required this.onColor,
    required this.penOnly,
    required this.onPenOnly,
    required this.eraser,
    required this.onEraser,
    required this.onUndo,
    required this.onRedo,
    required this.canUndo,
    required this.canRedo,
    required this.onClear,
    required this.onFit,
  });

  final BrushPreset preset;
  final ValueChanged<BrushPreset> onPreset;
  final List<Color> colors;
  final Color color;
  final ValueChanged<Color> onColor;
  final bool penOnly;
  final ValueChanged<bool> onPenOnly;
  final bool eraser;
  final ValueChanged<bool> onEraser;
  final VoidCallback onUndo;
  final VoidCallback onRedo;
  final bool canUndo;
  final bool canRedo;
  final VoidCallback onClear;
  final VoidCallback onFit;

  @override
  Widget build(BuildContext context) => Material(
    color: Colors.black54,
    borderRadius: BorderRadius.circular(14),
    child: Padding(
      padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 4),
      child: Wrap(
        crossAxisAlignment: WrapCrossAlignment.center,
        spacing: 6,
        children: [
          for (final p in BrushPreset.values)
            ChoiceChip(label: Text(p.name), selected: p == preset, onSelected: (_) => onPreset(p)),
          const SizedBox(width: 8),
          for (final c in colors)
            GestureDetector(
              onTap: () => onColor(c),
              child: Container(
                width: 26,
                height: 26,
                decoration: BoxDecoration(
                  color: c,
                  shape: BoxShape.circle,
                  border: Border.all(color: c == color ? Colors.white : Colors.white24, width: c == color ? 3 : 1),
                ),
              ),
            ),
          const SizedBox(width: 8),
          FilterChip(label: const Text('Pen only'), selected: penOnly, onSelected: onPenOnly),
          IconButton(tooltip: 'Fit canvas', onPressed: onFit, icon: const Icon(Icons.fit_screen)),
          IconButton(tooltip: 'Clear', onPressed: onClear, icon: const Icon(Icons.delete_outline)),
        ],
      ),
    ),
  );
}

class _StatsLabel extends StatelessWidget {
  const _StatsLabel(this.stats, this.engine);
  final MPaintStats? stats;
  final MPaintEngine? engine;

  @override
  Widget build(BuildContext context) {
    final s = stats;
    final text = s == null
        ? ''
        : 'GPU ${engine?.adapterName ?? '?'}\n'
              'input to frame ${s.inputToFrameMs.toStringAsFixed(1)} ms (max ${s.inputToFrameMaxMs.toStringAsFixed(1)})\n'
              'frame ${s.frameMs.toStringAsFixed(1)} ms · ${s.frames} frames · ${s.dabs} dabs · '
              '${s.layerTiles} tiles · ${(s.gpuBytes / (1 << 20)).toStringAsFixed(0)} MB';
    return IgnorePointer(
      child: DecoratedBox(
        decoration: BoxDecoration(color: Colors.black54, borderRadius: BorderRadius.circular(8)),
        child: Padding(
          padding: const EdgeInsets.all(6),
          child: Text(
            text,
            style: const TextStyle(fontSize: 11, color: Colors.white70, fontFeatures: []),
          ),
        ),
      ),
    );
  }
}
