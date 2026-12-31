import 'dart:async';
import 'dart:math' as math;

import 'package:flutter/foundation.dart';
import 'package:flutter/gestures.dart';
import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart';

import 'engine.dart';
import 'samples.dart';
import 'view_transform.dart';

const _channel = MethodChannel('dev.mpaint/mpaint');

/// Views still letting go of their canvas, by canvas handle.
final _releasing = <int, Future<void>>{};

/// Shows an [MPaintCanvas] and draws on it with pen, finger or mouse.
///
/// One pointer paints. Two fingers move, zoom and rotate the canvas; a quick
/// two-finger tap undoes and a three-finger tap redoes. Once a stylus has been
/// seen, fingers stop painting, so a resting palm leaves no marks; [penOnly]
/// makes that the rule from the start. The flipped end of a stylus, and
/// [eraser], erase; [smudge] drags the paint instead.
class MPaintCanvasView extends StatefulWidget {
  /// Completes once every view that showed [canvas] has let go of it on the
  /// platform side. Await this before [MPaintCanvas.dispose] when a canvas is
  /// swapped for another while the app runs.
  static Future<void> whenReleased(MPaintCanvas canvas) => _releasing[canvas.handle.address] ?? Future<void>.value();

  const MPaintCanvasView({
    super.key,
    required this.canvas,
    this.layer,
    this.penOnly = false,
    this.eraser = false,
    this.smudge = false,
    this.wet,
    this.cloneFrom,
    this.onPick,
    this.onPickEnd,
    this.onTapCanvas,
    this.onDragLine,
    this.transformLayer = false,
    this.onLayerTransform,
    this.onLasso,
    this.selectionOutlines = const [],
    this.onHoldPick,
    this.onHoldPickEnd,
    this.onFourFingerTap,
    this.onFingerTap,
    this.onButton,
    this.onShapeSnapped,
    this.symmetry = MPaintSymmetry.off,
    this.guides = MPaintGuides.off,
    this.panWithMouse = false,
    this.panOnly = false,
    this.penResponse = PenResponse.linear,
    this.tapGestures = true,
    this.deskColor = const Color(0xFF2A2A2D),
    this.fitPadding = EdgeInsets.zero,
    this.onViewChanged,
    this.onStrokeEnd,
    this.onGuidesChanged,
    this.guidesEditing = false,
    this.onCanvasDrag,
    this.ringRadius,
    this.viewLocked = false,
    this.overlay,
  });

  final MPaintCanvas canvas;

  /// The layer strokes go to (an id); null means the bottom layer.
  final int? layer;
  final bool penOnly;
  final bool eraser;

  /// Strokes smudge the paint under the brush instead of painting.
  final bool smudge;

  /// Strokes are wet watercolour that flows and dries, with this much
  /// water (0 to 1); see [MPaintCanvas.beginStroke].
  final double? wet;

  /// The clone tool: when set, it is called with the canvas point where
  /// each stroke starts and gives how far away (that point minus the
  /// source, in canvas pixels) the stroke copies paint from. Returning null
  /// paints normally.
  final Offset? Function(Offset start)? cloneFrom;

  /// When set, the pen or finger picks colours instead of painting: this
  /// gets the colour under it as it moves (an eyedropper). Gestures still
  /// work.
  final ValueChanged<Color>? onPick;

  /// Called when the pen or finger that was picking colours lifts.
  final VoidCallback? onPickEnd;

  /// When set, a tap reports its canvas position here instead of painting
  /// (for a fill tool). Gestures still work.
  final ValueChanged<Offset>? onTapCanvas;

  /// When set, a drag reports a line from where it started to where the
  /// pointer is, in canvas pixels, with `done` true when it lifts (for a
  /// gradient). The line is drawn over the canvas while dragging. A short
  /// tap still goes to [onTapCanvas].
  final void Function(Offset from, Offset to, bool done)? onDragLine;

  /// While true, one pointer drags the layer being transformed and two
  /// fingers move, turn and resize it, instead of the canvas. Start the
  /// transform with [MPaintCanvas.beginTransform] first; the view sends
  /// each new map to [MPaintCanvas.layerTransform] and to [onLayerTransform].
  final bool transformLayer;
  final ValueChanged<ViewTransform>? onLayerTransform;

  /// When set, the pen or finger draws a lasso instead of painting: the
  /// closed outline, in canvas pixels, comes here when it lifts (pass it to
  /// [MPaintCanvas.selectLasso]). Gestures still work.
  final ValueChanged<List<Offset>>? onLasso;

  /// Outlines in canvas pixels drawn over the canvas as a dashed line, to
  /// show what is selected.
  final List<List<Offset>> selectionOutlines;

  /// When set, holding the pen or finger still on the canvas for a moment
  /// drops that stroke and picks colours instead until it lifts.
  final ValueChanged<Color>? onHoldPick;
  final VoidCallback? onHoldPickEnd;

  /// A tap with four fingers (when [tapGestures] is on).
  final VoidCallback? onFourFingerTap;

  /// A quick tap with two, three or four fingers (when [tapGestures] is
  /// on). When given, it takes the place of the usual undo, redo and
  /// [onFourFingerTap], so the app can set what each tap does.
  final ValueChanged<int>? onFingerTap;

  /// A pen touches down with a side button held, or a mouse's back or
  /// forward button is pressed. That touch then draws nothing. Without it
  /// the pen draws whatever buttons are held.
  final ValueChanged<MPaintButton>? onButton;
  final bool tapGestures;
  final Color deskColor;

  /// Draws faint lines where [MPaintCanvas.symmetry] repeats strokes. Pass
  /// the same value as the canvas's.
  final MPaintSymmetry symmetry;

  /// Draws the drawing guide's lines. Pass the same value as the canvas's.
  final MPaintGuides guides;

  /// QuickShape: when set, holding the pen still for half a second at the
  /// end of a stroke turns it into the line, ellipse or box it looks like,
  /// and this is told which. Null leaves strokes as drawn.
  final ValueChanged<MPaintShape>? onShapeSnapped;

  /// When true, dragging with the main mouse button moves the canvas instead
  /// of drawing: for holding Space on a computer. The middle button always
  /// moves it.
  final bool panWithMouse;

  /// When true, dragging with one finger, a pen or the mouse moves the
  /// canvas instead of drawing: a hand tool, for people who can't pinch.
  final bool panOnly;

  /// How pen pressure maps to brush pressure (see [PenResponse]).
  final PenResponse penResponse;

  /// Space kept clear around the canvas when it is fitted to the view, in
  /// logical pixels, so toolbars drawn over the view don't cover it.
  final EdgeInsets fitPadding;
  final ValueChanged<ViewTransform>? onViewChanged;
  final VoidCallback? onStrokeEnd;

  /// When set, the guide's points (vanishing points, a ruler's ends and
  /// its middle) can be dragged, and each change comes here. Pass it back
  /// in [guides] and to [MPaintCanvas.guides].
  final ValueChanged<MPaintGuides>? onGuidesChanged;

  /// While true (say, with a guides panel open), a ruler can also be moved
  /// as a whole by the ring in its middle, and the points are drawn larger.
  final bool guidesEditing;

  /// When set, the pen or finger reports where it is on the canvas and how
  /// far it moved instead of painting (for liquify). Gestures still work.
  final void Function(Offset at, Offset delta, MPaintDragPhase phase)? onCanvasDrag;

  /// A circle of this radius, in canvas pixels, is drawn where the pen or
  /// mouse is, to show a tool's reach.
  final double? ringRadius;

  /// Fingers, the mouse and the trackpad no longer move, zoom or turn the
  /// canvas (buttons and [zoomBy], [fit] and the like still do), so a
  /// stray pinch can't shift a drawing set up just so.
  final bool viewLocked;

  /// Draws the app's own marks over the canvas, such as picked strokes:
  /// `toScreen` turns a canvas point into this widget's coordinates. A new
  /// function each build redraws them.
  final void Function(Canvas canvas, Offset Function(Offset canvasPoint) toScreen)? overlay;

  @override
  State<MPaintCanvasView> createState() => MPaintCanvasViewState();
}

/// Where an [MPaintCanvasView.onCanvasDrag] drag is.
enum MPaintDragPhase { start, move, end, cancel }

class MPaintCanvasViewState extends State<MPaintCanvasView> {
  int? _textureId;
  Size _physical = Size.zero;
  Future<void>? _pending;
  ViewTransform _view = ViewTransform.identity;
  ViewTransform _toCanvas = ViewTransform.identity;

  /// Bumped when the outlines drawn over the canvas need repainting.
  final ValueNotifier<int> _overlay = ValueNotifier(0);
  int? _lassoing;
  List<Offset>? _lasso;

  /// Touch and hold to pick a colour.
  Timer? _holdTimer;

  /// QuickShape's timer, and where the pen last came to rest.
  Timer? _shapeTimer;
  Offset _shapeAnchor = Offset.zero;
  bool _shapeTried = false;
  Offset _holdAt = Offset.zero, _holdLast = Offset.zero;
  bool _holdPicking = false;
  bool _userMoved = false;
  double _dpr = 1;

  final _writer = SampleWriter();
  final _buffer = Float32List(sampleStride * 8);
  final Map<int, Offset> _active = {};
  int? _drawing;
  Duration? _strokeStart;
  bool _stylusSeen = false;

  // Multi-finger taps: when the first finger went down, how many fingers
  // were down at most, and whether any moved.
  Duration? _tapStart;
  int _tapFingers = 0;
  bool _tapMoved = false;
  final Map<int, Offset> _tapOrigin = {};

  int? _g1, _g2;
  Offset _gStart1 = Offset.zero, _gStart2 = Offset.zero;
  ViewTransform _gStartView = ViewTransform.identity;

  /// Current canvas-to-view transform in physical pixels.
  ViewTransform get view => _view;

  set view(ViewTransform t) {
    if (!t.isValid) return;
    _userMoved = true;
    _setView(t);
  }

  /// Zooms by [factor] around [at] (logical pixels in this widget; the
  /// middle when null).
  void zoomBy(double factor, {Offset? at}) {
    if (!factor.isFinite || factor <= 0) return;
    final s = (_view.scale * factor).clamp(minScale, maxScale) / _view.scale;
    _changeView(ViewTransform.about(_focal(at), scale: s));
  }

  /// Turns the canvas by [radians] around the middle of the view.
  void rotateBy(double radians) {
    if (!radians.isFinite) return;
    _changeView(ViewTransform.about(_focal(null), rotation: radians));
  }

  /// Moves the canvas by [delta] logical pixels.
  void panBy(Offset delta) {
    final d = delta * _dpr;
    _changeView(ViewTransform(1, 0, 0, 1, d.dx, d.dy));
  }

  /// Smallest and largest zoom the mouse, trackpad and keys allow.
  static const minScale = 0.02, maxScale = 64.0;

  Offset _focal(Offset? at) => at != null ? at * _dpr : Offset(_physical.width / 2, _physical.height / 2);

  void _changeView(ViewTransform step) {
    final t = _view.then(step);
    if (!t.isValid) return;
    _userMoved = true;
    _setView(t);
  }

  // A drag that moves the canvas with the mouse, and a trackpad gesture.
  int? _mousePan;
  Offset _mousePanLast = Offset.zero;
  double _padScale = 1, _padRotation = 0;
  Offset _padPan = Offset.zero;

  void _onSignal(PointerSignalEvent e) {
    if (widget.viewLocked) return;
    if (e is PointerScrollEvent) {
      final keys = HardwareKeyboard.instance;
      if (keys.isControlPressed || keys.isMetaPressed) {
        zoomBy(math.exp(-e.scrollDelta.dy / 300), at: e.localPosition);
      } else if (keys.isShiftPressed && e.scrollDelta.dx == 0) {
        panBy(Offset(-e.scrollDelta.dy, 0));
      } else {
        panBy(-e.scrollDelta);
      }
    } else if (e is PointerScaleEvent) {
      zoomBy(e.scale, at: e.localPosition);
    }
  }

  void _onPadStart(PointerPanZoomStartEvent e) {
    _padScale = 1;
    _padRotation = 0;
    _padPan = Offset.zero;
  }

  void _onPadUpdate(PointerPanZoomUpdateEvent e) {
    if (widget.viewLocked) return;
    panBy(e.pan - _padPan);
    _padPan = e.pan;
    if (e.scale > 0 && _padScale > 0) zoomBy(e.scale / _padScale, at: e.localPosition);
    _padScale = e.scale;
    final turn = e.rotation - _padRotation;
    _padRotation = e.rotation;
    if (turn != 0) {
      _changeView(ViewTransform.about(e.localPosition * _dpr, rotation: turn));
    }
  }

  bool _flipped = false;

  /// Whether the view is shown mirrored left to right.
  bool get flipped => _flipped;

  /// Mirrors the view left to right around the middle of the screen, or
  /// back. Only the screen changes, not the drawing: a fresh look shows
  /// mistakes the eye has got used to.
  void flipView() {
    if (_physical.isEmpty) return;
    _flipped = !_flipped;
    _setView(_view.then(_mirror));
  }

  ViewTransform get _mirror => ViewTransform(-1, 0, 0, 1, _physical.width, 0);

  /// Fits the whole canvas in the view again.
  void fit() {
    _userMoved = false;
    _fit();
  }

  /// The layer transform being built, canvas to canvas.
  ViewTransform _xf = ViewTransform.identity;
  ViewTransform _xfStart = ViewTransform.identity;
  int? _xfDrag;
  Offset _xfDragStart = Offset.zero;

  void _setLayerTransform(ViewTransform t) {
    if (!t.isValid) return;
    _xf = t;
    widget.canvas.layerTransform = t;
    widget.onLayerTransform?.call(t);
  }

  @override
  void didUpdateWidget(MPaintCanvasView oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (!identical(oldWidget.selectionOutlines, widget.selectionOutlines) ||
        oldWidget.symmetry != widget.symmetry ||
        oldWidget.guides != widget.guides ||
        !identical(oldWidget.overlay, widget.overlay)) {
      _overlay.value++;
    }
    if (oldWidget.onLasso != null && widget.onLasso == null && _lasso != null) {
      _lasso = null;
      _lassoing = null;
      _overlay.value++;
    }
    if (oldWidget.transformLayer != widget.transformLayer) {
      _xf = ViewTransform.identity;
      _xfDrag = null;
    }
    if (oldWidget.deskColor != widget.deskColor) widget.canvas.deskColor = widget.deskColor;
    if (oldWidget.fitPadding != widget.fitPadding && !_userMoved) _fit();
  }

  @override
  void dispose() {
    if (_drawing != null) widget.canvas.cancelStroke();
    final handle = widget.canvas.handle.address;
    final pending = _pending ?? Future<void>.value();
    final done = pending
        .then((_) => _textureId != null ? _channel.invokeMethod<void>('disposeView', {'canvas': handle}) : null)
        .catchError((Object _) {});
    _releasing[handle] = done;
    unawaited(done.whenComplete(() => _releasing.remove(handle)));
    _overlay.dispose();
    _holdTimer?.cancel();
    _shapeTimer?.cancel();
    super.dispose();
  }

  void _setView(ViewTransform t) {
    _view = t;
    _toCanvas = t.inverse() ?? ViewTransform.identity;
    _overlay.value++;
    widget.canvas.view = t;
    widget.onViewChanged?.call(t);
  }

  void _fit() {
    if (_physical.isEmpty) return;
    final p = widget.fitPadding * _dpr;
    final area = Size(
      (_physical.width - p.horizontal).clamp(1.0, double.infinity),
      (_physical.height - p.vertical).clamp(1.0, double.infinity),
    );
    final t = ViewTransform.fit(
      Size(widget.canvas.width.toDouble(), widget.canvas.height.toDouble()),
      area,
      margin: 12 * _dpr,
    );
    final fitted = ViewTransform(t.a, t.b, t.c, t.d, t.tx + p.left, t.ty + p.top);
    _setView(_flipped ? fitted.then(_mirror) : fitted);
  }

  void _ensureTarget(Size physical) {
    if (physical == _physical || physical.isEmpty) return;
    _physical = physical;
    final w = physical.width.round(), h = physical.height.round();
    final handle = widget.canvas.handle.address;
    final previous = _pending ?? Future<void>.value();
    _pending = previous.then((_) async {
      if (!mounted) return;
      if (_textureId == null) {
        widget.canvas.deskColor = widget.deskColor;
        final id = await _channel.invokeMethod<int>('createView', {'canvas': handle, 'width': w, 'height': h});
        if (!mounted) {
          await _channel.invokeMethod<void>('disposeView', {'canvas': handle});
          return;
        }
        setState(() => _textureId = id);
      } else {
        final id = await _channel.invokeMethod<int>('resizeView', {'canvas': handle, 'width': w, 'height': h});
        // iOS makes a new texture on resize; Android keeps the same one.
        if (id != null && id != _textureId && mounted) setState(() => _textureId = id);
      }
      if (!_userMoved) {
        _fit();
      } else {
        _setView(_view);
      }
    });
  }

  bool _mayDraw(PointerEvent e) {
    final isPen = e.kind == PointerDeviceKind.stylus || e.kind == PointerDeviceKind.invertedStylus;
    if (isPen) return true;
    if (e.kind == PointerDeviceKind.touch) return !(widget.penOnly || _stylusSeen);
    return e.kind == PointerDeviceKind.mouse && e.buttons == kPrimaryMouseButton;
  }

  void _push(PointerEvent e) {
    final end = _writer.write(e, _dpr, _toCanvas, _buffer, 0);
    widget.canvas.pushSamples(Float32List.sublistView(_buffer, 0, end));
  }

  void _onDown(PointerDownEvent e) {
    final mouse = e.kind == PointerDeviceKind.mouse;
    if (_mousePan == null &&
        _drawing == null &&
        ((widget.panOnly && _active.isEmpty) ||
            (mouse &&
                ((e.buttons & kMiddleMouseButton) != 0 ||
                    (widget.panWithMouse && (e.buttons & kPrimaryMouseButton) != 0))))) {
      _mousePan = e.pointer;
      _mousePanLast = e.localPosition;
      return;
    }
    if (e.kind == PointerDeviceKind.stylus || e.kind == PointerDeviceKind.invertedStylus) _stylusSeen = true;
    final pos = e.localPosition * _dpr;
    _active[e.pointer] = pos;
    if (e.kind == PointerDeviceKind.touch) {
      if (_tapOrigin.isEmpty) {
        _tapStart = e.timeStamp;
        _tapFingers = 0;
        _tapMoved = false;
      }
      _tapOrigin[e.pointer] = pos;
      _tapFingers = _tapOrigin.length > _tapFingers ? _tapOrigin.length : _tapFingers;
    }
    final touches = _active.keys.where((k) => k != _drawing || _drawingIsTouch).toList();
    if (e.kind == PointerDeviceKind.touch && touches.length == 2) {
      // A second finger right after the first turns a would-be stroke into
      // a gesture.
      if (_lassoing != null) {
        _lassoing = null;
        _lasso = null;
        _overlay.value++;
      }
      if (_canvasDragging != null) {
        _canvasDragging = null;
        widget.onCanvasDrag?.call(_canvasDragLast, Offset.zero, MPaintDragPhase.end);
      }
      _guideDrag = null;
      if (_drawing != null && _drawingIsTouch) {
        final young = _strokeStart != null && e.timeStamp - _strokeStart! < const Duration(milliseconds: 250);
        if (young) {
          widget.canvas.cancelStroke();
        } else {
          widget.canvas.endStroke();
        }
        _drawing = null;
      }
      _startGesture(touches[0], touches[1]);
      return;
    }
    if (widget.transformLayer) {
      final pointers = _active.keys.toList();
      if (pointers.length >= 2) {
        _xfDrag = null;
        _xfStart = _xf;
        _g1 = pointers[0];
        _g2 = pointers[1];
        _gStart1 = _active[_g1!] ?? Offset.zero;
        _gStart2 = _active[_g2!] ?? Offset.zero;
      } else if (_g1 == null) {
        _xfDrag = e.pointer;
        _xfDragStart = _toCanvas.apply(pos);
        _xfStart = _xf;
      }
      return;
    }
    if (widget.onGuidesChanged != null && !widget.guides.isOff && _drawing == null && _g1 == null) {
      final hit = _guideHit(e.localPosition);
      if (hit != null) {
        _guideDrag = e.pointer;
        _guideHandle = hit;
        _guideStart = widget.guides;
        _guideFrom = _toCanvas.apply(pos);
        return;
      }
    }
    if (widget.onCanvasDrag != null) {
      if (_drawing == null && _canvasDragging == null && _g1 == null && _mayDraw(e)) {
        _canvasDragging = e.pointer;
        final p = _toCanvas.apply(pos);
        _canvasDragLast = p;
        _ringAt = p;
        _overlay.value++;
        widget.onCanvasDrag!(p, Offset.zero, MPaintDragPhase.start);
      }
      return;
    }
    if (widget.onLasso != null) {
      if (_drawing == null && _lassoing == null && _g1 == null && _mayDraw(e)) {
        _lassoing = e.pointer;
        _lasso = [_toCanvas.apply(pos)];
        _overlay.value++;
      }
      return;
    }
    if (widget.onTapCanvas != null || widget.onDragLine != null) {
      if (_drawing == null && _tapping == null && _g1 == null && _mayDraw(e)) {
        _tapping = e.pointer;
        _tapAt = e.localPosition;
        _dragLine = null;
      }
      return;
    }
    if (widget.onPick != null) {
      if (_drawing == null && _picking == null && _g1 == null && _mayDraw(e)) {
        _picking = e.pointer;
        _pick(e.localPosition, force: true);
      }
      return;
    }
    if (_drawing == null && _g1 == null && _mayDraw(e)) {
      _drawing = e.pointer;
      _drawingIsTouch = e.kind == PointerDeviceKind.touch;
      _strokeStart = e.timeStamp;
      _writer
        ..response = widget.penResponse
        ..begin(e);
      _shapeTried = false;
      _shapeAnchor = e.localPosition;
      _shapeTimer?.cancel();
      final erase = widget.eraser || e.kind == PointerDeviceKind.invertedStylus;
      widget.canvas.beginStroke(
        layer: widget.layer,
        erase: erase,
        smudge: widget.smudge && !erase,
        cloneFrom: erase ? null : widget.cloneFrom?.call(_toCanvas.apply(e.localPosition * _dpr)),
        wet: erase || widget.smudge ? null : widget.wet,
      );
      _push(e);
      if (widget.onHoldPick != null) {
        final pointer = e.pointer;
        _holdAt = e.localPosition;
        _holdLast = e.localPosition;
        _holdTimer?.cancel();
        _holdTimer = Timer(const Duration(milliseconds: 450), () {
          if (!mounted || _drawing != pointer) return;
          widget.canvas.cancelStroke();
          _drawing = null;
          _picking = pointer;
          _holdPicking = true;
          _pick(_holdLast, force: true);
        });
      }
    }
  }

  bool _drawingIsTouch = false;

  /// Restarts QuickShape's wait each time the pen moves more than a few
  /// pixels; when it rests half a second, the stroke snaps once.
  void _armShape(PointerEvent e) {
    final onSnap = widget.onShapeSnapped;
    if (onSnap == null || _shapeTried) return;
    if ((e.localPosition - _shapeAnchor).distance < 4) return;
    _shapeAnchor = e.localPosition;
    final pointer = e.pointer;
    _shapeTimer?.cancel();
    _shapeTimer = Timer(const Duration(milliseconds: 500), () {
      if (!mounted || _drawing != pointer || _shapeTried) return;
      _shapeTried = true;
      final shape = widget.canvas.snapShape();
      if (shape != null) widget.onShapeSnapped?.call(shape);
    });
  }

  int? _picking;
  int? _tapping;
  Offset _tapAt = Offset.zero;

  int? _canvasDragging;
  Offset _canvasDragLast = Offset.zero;

  /// Where the tool ring is drawn, in canvas pixels.
  Offset? _ringAt;

  int? _guideDrag;
  int _guideHandle = 0;
  MPaintGuides _guideStart = MPaintGuides.off;
  Offset _guideFrom = Offset.zero;

  /// The guide's draggable points: 0 left, 1 right, 2 third, 3 a ruler's
  /// middle.
  List<(int, Offset)> _guideHandles() {
    final g = widget.guides;
    return switch (g.kind) {
      MPaintGuideKind.onePoint => [(0, g.left)],
      MPaintGuideKind.twoPoint => [(0, g.left), (1, g.right)],
      MPaintGuideKind.threePoint => [(0, g.left), (1, g.right), (2, g.third)],
      MPaintGuideKind.ruler => [(0, g.left), (1, g.right), if (widget.guidesEditing) (3, (g.left + g.right) / 2)],
      // The centre moves the whole ellipse; the other two shape it.
      MPaintGuideKind.ellipse => [(3, g.left), (1, g.right), (2, g.third)],
      _ => const [],
    };
  }

  int? _guideHit(Offset local) {
    int? best;
    var bestD = 26.0;
    for (final (i, p) in _guideHandles()) {
      final d = (_view.apply(p) / _dpr - local).distance;
      if (d < bestD) {
        best = i;
        bestD = d;
      }
    }
    return best;
  }

  void _dragGuide(Offset localPx) {
    final d = _toCanvas.apply(localPx) - _guideFrom;
    final g = _guideStart;
    final next = switch ((_guideHandle, g.kind)) {
      // One- and two-point keep both points on one horizon.
      (0, MPaintGuideKind.twoPoint) => g.copyWith(left: g.left + d, right: Offset(g.right.dx, g.left.dy + d.dy)),
      (1, MPaintGuideKind.twoPoint) => g.copyWith(right: g.right + d, left: Offset(g.left.dx, g.right.dy + d.dy)),
      // Turning the main axis turns the other with it.
      (1, MPaintGuideKind.ellipse) => () {
        final e = g.ellipse;
        final right = g.right + d;
        final a = right - g.left;
        final dir = a.direction;
        return g.copyWith(right: right, third: g.left + Offset.fromDirection(dir - math.pi / 2, e.ry));
      }(),
      (3, MPaintGuideKind.ellipse) => g.copyWith(left: g.left + d, right: g.right + d, third: g.third + d),
      (0, _) => g.copyWith(left: g.left + d),
      (1, _) => g.copyWith(right: g.right + d),
      (2, _) => g.copyWith(third: g.third + d),
      _ => g.copyWith(left: g.left + d, right: g.right + d),
    };
    widget.onGuidesChanged?.call(next);
  }

  /// The line being dragged for [MPaintCanvasView.onDragLine], in canvas pixels.
  (Offset, Offset)? _dragLine;
  Duration _lastPick = Duration.zero;
  final _pickClock = Stopwatch()..start();

  void _pick(Offset local, {bool force = false}) {
    final now = _pickClock.elapsed;
    // About once a frame is plenty, and each pick waits on the engine.
    if (!force && now - _lastPick < const Duration(milliseconds: 30)) return;
    _lastPick = now;
    final c = widget.canvas.pickColor(_toCanvas.apply(local * _dpr));
    if (c != null) (_holdPicking ? widget.onHoldPick : widget.onPick)?.call(c);
  }

  /// The layer transform being shown (canvas to canvas) while
  /// [MPaintCanvasView.transformLayer] is on.
  ViewTransform get layerTransform => _xf;

  /// Replaces the layer transform, as a Flip or Reset button would.
  void setLayerTransform(ViewTransform t) {
    _xfStart = t;
    _setLayerTransform(t);
  }

  void _startGesture(int a, int b) {
    _holdTimer?.cancel();
    // In transform mode the fingers move the layer from where it is now.
    _xfStart = _xf;
    _xfDrag = null;
    _g1 = a;
    _g2 = b;
    _gStart1 = _active[a] ?? Offset.zero;
    _gStart2 = _active[b] ?? Offset.zero;
    _gStartView = _view;
  }

  /// Pointers that went down with a pen or mouse button and draw nothing.
  final _buttonPointers = <int>{};

  void _onMove(PointerMoveEvent e) {
    if (e.pointer == _mousePan) {
      if (!widget.viewLocked) panBy(e.localPosition - _mousePanLast);
      _mousePanLast = e.localPosition;
      return;
    }
    final origin = _tapOrigin[e.pointer];
    if (origin != null && (e.localPosition * _dpr - origin).distance > 12 * _dpr) _tapMoved = true;
    if (e.pointer == _guideDrag) {
      _dragGuide(e.localPosition * _dpr);
      return;
    }
    if (e.pointer == _canvasDragging) {
      final p = _toCanvas.apply(e.localPosition * _dpr);
      final delta = p - _canvasDragLast;
      _canvasDragLast = p;
      _ringAt = p;
      _overlay.value++;
      widget.onCanvasDrag?.call(p, delta, MPaintDragPhase.move);
      return;
    }
    if (e.pointer == _drawing) {
      _push(e);
      _holdLast = e.localPosition;
      if ((e.localPosition - _holdAt).distance > 8) _holdTimer?.cancel();
      _armShape(e);
      return;
    }
    if (e.pointer == _picking) {
      _pick(e.localPosition);
      return;
    }
    if (e.pointer == _tapping && widget.onDragLine != null && _g1 == null) {
      if (_dragLine != null || (e.localPosition - _tapAt).distance >= 12) {
        final from = _toCanvas.apply(_tapAt * _dpr), to = _toCanvas.apply(e.localPosition * _dpr);
        _dragLine = (from, to);
        _overlay.value++;
        widget.onDragLine!(from, to, false);
      }
      return;
    }
    if (e.pointer == _lassoing) {
      final p = _toCanvas.apply(e.localPosition * _dpr);
      final pts = _lasso;
      // A point every two screen pixels or so is plenty.
      if (pts != null && (pts.isEmpty || (_view.apply(p) - _view.apply(pts.last)).distance >= 2 * _dpr)) {
        pts.add(p);
        _overlay.value++;
      }
      return;
    }
    _active[e.pointer] = e.localPosition * _dpr;
    if (widget.transformLayer) {
      if (e.pointer == _xfDrag) {
        final d = _toCanvas.apply(e.localPosition * _dpr) - _xfDragStart;
        _setLayerTransform(_xfStart.then(ViewTransform(1, 0, 0, 1, d.dx, d.dy)));
      } else if (_g1 != null && (e.pointer == _g1 || e.pointer == _g2)) {
        final now1 = _active[_g1!], now2 = _active[_g2!];
        if (now1 == null || now2 == null) return;
        // The fingers' motion in canvas pixels, applied to the layer.
        final delta = ViewTransform.twoPoint(
          _toCanvas.apply(_gStart1),
          _toCanvas.apply(_gStart2),
          _toCanvas.apply(now1),
          _toCanvas.apply(now2),
        );
        if (delta != null) _setLayerTransform(_xfStart.then(delta));
      }
      return;
    }
    if (_g1 != null && (e.pointer == _g1 || e.pointer == _g2)) {
      final now1 = _active[_g1!], now2 = _active[_g2!];
      if (now1 == null || now2 == null) return;
      final delta = ViewTransform.twoPoint(_gStart1, _gStart2, now1, now2);
      if (delta != null && !widget.viewLocked) {
        _userMoved = true;
        _setView(_gStartView.then(delta));
      }
    }
  }

  void _onUp(PointerEvent e, {required bool cancelled}) {
    if (e.pointer == _mousePan) {
      _mousePan = null;
      return;
    }
    _active.remove(e.pointer);
    if (e.pointer == _guideDrag) _guideDrag = null;
    if (e.pointer == _canvasDragging) {
      _canvasDragging = null;
      widget.onCanvasDrag?.call(_canvasDragLast, Offset.zero, cancelled ? MPaintDragPhase.cancel : MPaintDragPhase.end);
    }
    if (_tapOrigin.remove(e.pointer) != null && _tapOrigin.isEmpty) {
      final quick = _tapStart != null && e.timeStamp - _tapStart! < const Duration(milliseconds: 300);
      if (widget.tapGestures && !widget.transformLayer && quick && !_tapMoved && !cancelled) {
        if (widget.onFingerTap case final tap? when _tapFingers >= 2 && _tapFingers <= 4) {
          tap(_tapFingers);
        } else {
          if (_tapFingers == 2) widget.canvas.undo();
          if (_tapFingers == 3) widget.canvas.redo();
          if (_tapFingers == 4) widget.onFourFingerTap?.call();
        }
      }
    }
    if (e.pointer == _xfDrag) _xfDrag = null;
    if (e.pointer == _lassoing) {
      final pts = _lasso;
      _lassoing = null;
      _lasso = null;
      _overlay.value++;
      if (!cancelled && pts != null && pts.length >= 3) widget.onLasso?.call(pts);
    }
    if (e.pointer == _tapping && _dragLine != null) {
      final line = _dragLine!;
      _tapping = null;
      _dragLine = null;
      _overlay.value++;
      if (!cancelled && _g1 == null) widget.onDragLine?.call(line.$1, line.$2, true);
    }
    if (e.pointer == _tapping) {
      _tapping = null;
      // Only a tap, not a drag or the start of a two-finger gesture.
      final still = (e.localPosition - _tapAt).distance < 12;
      if (!cancelled && still && _g1 == null) widget.onTapCanvas?.call(_toCanvas.apply(e.localPosition * _dpr));
    }
    if (e.pointer == _picking) {
      if (!cancelled) _pick(e.localPosition, force: true);
      _picking = null;
      if (_holdPicking) {
        _holdPicking = false;
        widget.onHoldPickEnd?.call();
      } else {
        widget.onPickEnd?.call();
      }
    }
    if (e.pointer == _drawing) {
      _holdTimer?.cancel();
      _shapeTimer?.cancel();
    }
    if (e.pointer == _drawing) {
      if (cancelled) {
        widget.canvas.cancelStroke();
      } else {
        _push(e);
        widget.canvas.endStroke();
        widget.onStrokeEnd?.call();
      }
      _drawing = null;
    }
    if (e.pointer == _g1 || e.pointer == _g2) {
      _g1 = null;
      _g2 = null;
    }
  }

  @override
  Widget build(BuildContext context) {
    _dpr = MediaQuery.devicePixelRatioOf(context);
    return LayoutBuilder(
      builder: (context, constraints) {
        final size = constraints.biggest;
        if (size.isFinite) {
          final physical = Size((size.width * _dpr).roundToDouble(), (size.height * _dpr).roundToDouble());
          // Platform calls are async, so start them after this frame.
          if (physical != _physical) {
            WidgetsBinding.instance.addPostFrameCallback((_) => _ensureTarget(physical));
          }
        }
        return Listener(
          behavior: HitTestBehavior.opaque,
          onPointerDown: (e) {
            final b = widget.onButton == null ? null : MPaintButton.of(e.kind, e.buttons);
            if (b == null) return _onDown(e);
            _buttonPointers.add(e.pointer);
            widget.onButton!(b);
          },
          onPointerMove: (e) {
            if (!_buttonPointers.contains(e.pointer)) _onMove(e);
          },
          onPointerUp: (e) {
            if (!_buttonPointers.remove(e.pointer)) _onUp(e, cancelled: false);
          },
          onPointerCancel: (e) {
            if (!_buttonPointers.remove(e.pointer)) _onUp(e, cancelled: true);
          },
          onPointerSignal: _onSignal,
          onPointerHover: widget.ringRadius == null
              ? null
              : (e) {
                  _ringAt = _toCanvas.apply(e.localPosition * _dpr);
                  _overlay.value++;
                },
          onPointerPanZoomStart: _onPadStart,
          onPointerPanZoomUpdate: _onPadUpdate,
          child: _textureId == null
              ? ColoredBox(color: widget.deskColor, child: const SizedBox.expand())
              : SizedBox.expand(
                  child: CustomPaint(
                    foregroundPainter: _OutlinePainter(this),
                    child: Texture(textureId: _textureId!, filterQuality: FilterQuality.none),
                  ),
                ),
        );
      },
    );
  }
}

/// Draws the selection outlines and the lasso being drawn as a black and
/// white dashed line, in canvas pixels mapped through the view.
class _OutlinePainter extends CustomPainter {
  _OutlinePainter(this.state) : super(repaint: state._overlay);

  final MPaintCanvasViewState state;

  @override
  void paint(Canvas canvas, Size size) {
    final outlines = [...state.widget.selectionOutlines, if (state._lasso != null) state._lasso!];
    final dpr = state._dpr;
    final view = state._view;
    final sym = state.widget.symmetry;
    final guides = state.widget.guides;
    if (!guides.isOff) {
      final c = state.widget.canvas;
      final size = Size(c.width.toDouble(), c.height.toDouble());
      final line = Paint()
        ..color = const Color(0x4D6E6E78)
        ..strokeWidth = 1;
      final corners = [Offset.zero, Offset(size.width, 0), Offset(size.width, size.height), Offset(0, size.height)];
      canvas.save();
      canvas.clipPath(Path()..addPolygon([for (final p in corners) view.apply(p) / dpr], true));
      for (final (a, b) in guides.lines(size)) {
        canvas.drawLine(view.apply(a) / dpr, view.apply(b) / dpr, line);
      }
      canvas.restore();
      final dot = Paint()..color = const Color(0xCC1E6FD9);
      final big = state.widget.guidesEditing ? 9.0 : (state.widget.onGuidesChanged != null ? 6.5 : 5.0);
      if (guides.isPerspective) {
        canvas.drawCircle(view.apply(guides.left) / dpr, big, dot);
        if (guides.kind != MPaintGuideKind.onePoint) canvas.drawCircle(view.apply(guides.right) / dpr, big, dot);
        if (guides.kind == MPaintGuideKind.threePoint) canvas.drawCircle(view.apply(guides.third) / dpr, big, dot);
      }
      if (guides.kind == MPaintGuideKind.ellipse) {
        final e = guides.ellipse;
        // The ellipse in canvas pixels, through the view.
        final path = Path();
        for (var i = 0; i <= 96; i++) {
          final t = i / 96 * 2 * math.pi;
          final local = Offset(math.cos(t) * e.rx, math.sin(t) * e.ry);
          final p = guides.left + Offset.fromDirection(local.direction + e.angle, local.distance);
          final s = view.apply(p) / dpr;
          i == 0 ? path.moveTo(s.dx, s.dy) : path.lineTo(s.dx, s.dy);
        }
        canvas.drawPath(
          path,
          Paint()
            ..color = const Color(0x261E6FD9)
            ..style = PaintingStyle.stroke
            ..strokeWidth = 14,
        );
        canvas.drawPath(
          path,
          Paint()
            ..color = const Color(0xB31E6FD9)
            ..style = PaintingStyle.stroke
            ..strokeWidth = 1.5,
        );
        canvas.drawCircle(view.apply(guides.right) / dpr, big, dot);
        canvas.drawCircle(view.apply(guides.third) / dpr, big, dot);
        canvas.drawCircle(
          view.apply(guides.left) / dpr,
          big,
          Paint()
            ..color = const Color(0xCC1E6FD9)
            ..style = PaintingStyle.stroke
            ..strokeWidth = 2,
        );
      }
      if (guides.kind == MPaintGuideKind.ruler) {
        final a = view.apply(guides.left) / dpr, b = view.apply(guides.right) / dpr;
        final dir = b - a;
        final len = dir.distance;
        if (len > 1) {
          // The ruler reaches across the whole view, with its ends marked.
          final u = dir / len;
          final far = size.longestSide * 4;
          canvas.drawLine(
            a - u * far,
            b + u * far,
            Paint()
              ..color = const Color(0x261E6FD9)
              ..strokeWidth = 14,
          );
          canvas.drawLine(
            a - u * far,
            b + u * far,
            Paint()
              ..color = const Color(0xB31E6FD9)
              ..strokeWidth = 1.5,
          );
        }
        canvas.drawCircle(a, big, dot);
        canvas.drawCircle(b, big, dot);
        if (state.widget.onGuidesChanged != null && state.widget.guidesEditing) {
          canvas.drawCircle(
            (a + b) / 2,
            big,
            Paint()
              ..color = const Color(0xCC1E6FD9)
              ..style = PaintingStyle.stroke
              ..strokeWidth = 2,
          );
        }
      }
    }
    if (!sym.isOff) {
      final c = state.widget.canvas;
      final guide = Paint()
        ..color = const Color(0x991E6FD9)
        ..strokeWidth = 1.2;
      final clip = Offset.zero & Size(c.width.toDouble(), c.height.toDouble());
      canvas.save();
      // Keep the lines on the canvas.
      final corners = [clip.topLeft, clip.topRight, clip.bottomRight, clip.bottomLeft];
      canvas.clipPath(Path()..addPolygon([for (final p in corners) view.apply(p) / dpr], true));
      for (final (a, b) in sym.guides(clip.size)) {
        canvas.drawLine(view.apply(a) / dpr, view.apply(b) / dpr, guide);
      }
      canvas.drawCircle(view.apply(sym.center) / dpr, 4, guide);
      canvas.restore();
    }
    final ring = state.widget.ringRadius, ringAt = state._ringAt;
    if (ring != null && ringAt != null) {
      final c = view.apply(ringAt) / dpr;
      final r = (view.apply(ringAt + Offset(ring, 0)) / dpr - c).distance;
      canvas.drawCircle(
        c,
        r,
        Paint()
          ..color = const Color(0xCC000000)
          ..style = PaintingStyle.stroke
          ..strokeWidth = 2.5,
      );
      canvas.drawCircle(
        c,
        r,
        Paint()
          ..color = const Color(0xFFFFFFFF)
          ..style = PaintingStyle.stroke
          ..strokeWidth = 1.2,
      );
    }
    final drag = state._dragLine;
    if (drag != null) {
      final a = view.apply(drag.$1) / dpr, b = view.apply(drag.$2) / dpr;
      final under = Paint()
        ..color = const Color(0xCC000000)
        ..strokeWidth = 3;
      final over = Paint()
        ..color = const Color(0xFFFFFFFF)
        ..strokeWidth = 1.5;
      canvas.drawLine(a, b, under);
      canvas.drawLine(a, b, over);
      for (final p in [a, b]) {
        canvas.drawCircle(p, 6, under);
        canvas.drawCircle(p, 4.5, over);
      }
    }
    state.widget.overlay?.call(canvas, (p) => view.apply(p) / dpr);
    if (outlines.isEmpty) return;
    final black = Paint()
      ..color = const Color(0xFF000000)
      ..style = PaintingStyle.stroke
      ..strokeWidth = 1.5;
    final white = Paint()
      ..color = const Color(0xFFFFFFFF)
      ..style = PaintingStyle.stroke
      ..strokeWidth = 1.5;
    for (final pts in outlines) {
      if (pts.length < 2) continue;
      final screen = [for (final p in pts) view.apply(p) / dpr];
      final closed = !identical(pts, state._lasso);
      if (closed) screen.add(screen.first);
      // Dashes of 6 logical pixels, white over black.
      var along = 0.0;
      for (var i = 0; i + 1 < screen.length; i++) {
        final a = screen[i], b = screen[i + 1];
        final len = (b - a).distance;
        if (len <= 0) continue;
        canvas.drawLine(a, b, black);
        var t = 0.0;
        while (t < len) {
          final phase = (along + t) % 12;
          final on = phase < 6;
          final step = on ? 6 - phase : 12 - phase;
          final end = (t + step).clamp(0.0, len);
          if (on) canvas.drawLine(a + (b - a) * (t / len), a + (b - a) * (end / len), white);
          t = end;
        }
        along += len;
      }
    }
  }

  @override
  bool shouldRepaint(_OutlinePainter old) => old.state != state;
}

/// A button besides the main one: a pen's side buttons or a mouse's back
/// and forward buttons.
enum MPaintButton {
  penButton,
  penSecondButton,
  mouseBack,
  mouseForward;

  /// The button a pointer went down with, if it is one of these.
  static MPaintButton? of(PointerDeviceKind kind, int buttons) => switch (kind) {
    PointerDeviceKind.stylus || PointerDeviceKind.invertedStylus when buttons & kPrimaryStylusButton != 0 => penButton,
    PointerDeviceKind.stylus ||
    PointerDeviceKind.invertedStylus when buttons & kSecondaryStylusButton != 0 => penSecondButton,
    PointerDeviceKind.mouse when buttons & kBackMouseButton != 0 => mouseBack,
    PointerDeviceKind.mouse when buttons & kForwardMouseButton != 0 => mouseForward,
    _ => null,
  };
}
