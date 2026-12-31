// Hand-written bindings to the C API in mpaint-ffi (include/mpaint.h).
// ignore_for_file: non_constant_identifier_names

import 'dart:convert' show utf8;
import 'dart:ffi';
import 'dart:io';
import 'dart:typed_data';

import 'package:ffi/ffi.dart';

final class MpStats extends Struct {
  @Uint64()
  external int frames;
  @Uint64()
  external int dabs;
  @Uint64()
  external int gpuBytes;
  @Float()
  external double inputToFrameMs;
  @Float()
  external double inputToFrameMaxMs;
  @Float()
  external double frameMs;
  @Uint32()
  external int layerTiles;
  @Uint32()
  external int undoSteps;
  @Uint32()
  external int redoSteps;
  @Uint64()
  external int layersRevision;
  @Float()
  external double waitMs;
  @Uint32()
  external int timelapseFrames;
}

final class MpBrush extends Struct {
  @Float()
  external double radius;
  @Float()
  external double hardness;
  @Float()
  external double flow;
  @Float()
  external double opacity;
  @Float()
  external double spacing;
  @Float()
  external double sizeMin;
  @Float()
  external double sizeGamma;
  @Float()
  external double flowMin;
  @Float()
  external double flowGamma;
  @Float()
  external double smoothing;
  @Float()
  external double angle;
  @Float()
  external double roundness;
  @Float()
  external double tiltShape;
  @Float()
  external double grain;
  @Float()
  external double grainScale;
  @Float()
  external double scatter;
  @Float()
  external double sizeJitter;
  @Float()
  external double flowJitter;
  @Float()
  external double angleJitter;
  @Float()
  external double followDirection;
  @Float()
  external double lightnessJitter;
  @Uint32()
  external int count;
  @Float()
  external double hueJitter;
  @Float()
  external double saturationJitter;
  @Float()
  external double speedSize;
  @Float()
  external double speedFlow;
  @Uint32()
  external int pixel;
}

final class MpLayer extends Struct {
  @Uint64()
  external int id;
  @Float()
  external double opacity;
  @Uint32()
  external int blend;
  @Uint32()
  external int tiles;
  @Bool()
  external bool visible;
  @Bool()
  external bool clipped;
  @Bool()
  external bool alphaLocked;
  @Bool()
  external bool mask;
  @Uint32()
  external int group;
}

final class MpGroup extends Struct {
  @Uint32()
  external int id;
  @Float()
  external double opacity;
  @Bool()
  external bool visible;
  @Bool()
  external bool collapsed;
}

DynamicLibrary _open() {
  final override = Platform.environment['MPAINT_FFI_LIB'];
  if (override != null) return DynamicLibrary.open(override);
  if (Platform.isAndroid || Platform.isLinux) return DynamicLibrary.open('libmpaint_ffi.so');
  if (Platform.isIOS || Platform.isMacOS) {
    try {
      return DynamicLibrary.open('mpaint_ffi.framework/mpaint_ffi');
    } on ArgumentError {
      // Already loaded by the app: look the symbols up in the process.
      return DynamicLibrary.process();
    }
  }
  if (Platform.isWindows) return DynamicLibrary.open('mpaint_ffi.dll');
  throw UnsupportedError('MPaint does not run on ${Platform.operatingSystem} yet');
}

/// The engine's C functions.
class Native {
  Native._(DynamicLibrary lib)
    : apiVersion = lib.lookupFunction<Uint32 Function(), int Function()>('mpaint_api_version'),
      lastError = lib.lookupFunction<Size Function(Pointer<Utf8>, Size), int Function(Pointer<Utf8>, int)>(
        'mpaint_last_error',
      ),
      engineNew = lib.lookupFunction<Pointer<Void> Function(), Pointer<Void> Function()>('mpaint_engine_new'),
      engineFree = lib.lookupFunction<Void Function(Pointer<Void>), void Function(Pointer<Void>)>('mpaint_engine_free'),
      engineAdapterName = lib
          .lookupFunction<
            Size Function(Pointer<Void>, Pointer<Utf8>, Size),
            int Function(Pointer<Void>, Pointer<Utf8>, int)
          >('mpaint_engine_adapter_name'),
      canvasNew = lib
          .lookupFunction<
            Pointer<Void> Function(Pointer<Void>, Uint32, Uint32, Uint32),
            Pointer<Void> Function(Pointer<Void>, int, int, int)
          >('mpaint_canvas_new'),
      canvasFree = lib.lookupFunction<Void Function(Pointer<Void>), void Function(Pointer<Void>)>('mpaint_canvas_free'),
      setBrushPreset = lib.lookupFunction<Bool Function(Pointer<Void>, Uint32), bool Function(Pointer<Void>, int)>(
        'mpaint_canvas_set_brush_preset',
      ),
      setBrush = lib
          .lookupFunction<
            Void Function(
              Pointer<Void>,
              Float,
              Float,
              Float,
              Float,
              Float,
              Float,
              Float,
              Float,
              Float,
              Float,
              Float,
              Float,
              Float,
              Float,
              Float,
            ),
            void Function(
              Pointer<Void>,
              double,
              double,
              double,
              double,
              double,
              double,
              double,
              double,
              double,
              double,
              double,
              double,
              double,
              double,
              double,
            )
          >('mpaint_canvas_set_brush'),
      setColor = lib.lookupFunction<Void Function(Pointer<Void>, Uint32), void Function(Pointer<Void>, int)>(
        'mpaint_canvas_set_color',
      ),
      beginStroke = lib.lookupFunction<Void Function(Pointer<Void>, Uint64), void Function(Pointer<Void>, int)>(
        'mpaint_canvas_begin_stroke',
      ),
      pushSamples = lib
          .lookupFunction<
            Void Function(Pointer<Void>, Pointer<Float>, Size),
            void Function(Pointer<Void>, Pointer<Float>, int)
          >('mpaint_canvas_push_samples', isLeaf: true),
      beginErase = lib.lookupFunction<Void Function(Pointer<Void>, Uint64), void Function(Pointer<Void>, int)>(
        'mpaint_canvas_begin_erase',
      ),
      pickColor = lib
          .lookupFunction<
            Bool Function(Pointer<Void>, Float, Float, Pointer<Uint32>),
            bool Function(Pointer<Void>, double, double, Pointer<Uint32>)
          >('mpaint_canvas_pick_color'),
      beginTransform = lib.lookupFunction<Void Function(Pointer<Void>, Uint64), void Function(Pointer<Void>, int)>(
        'mpaint_canvas_begin_transform',
      ),
      setTransform = lib
          .lookupFunction<
            Void Function(Pointer<Void>, Float, Float, Float, Float, Float, Float),
            void Function(Pointer<Void>, double, double, double, double, double, double)
          >('mpaint_canvas_set_transform'),
      endTransform = lib.lookupFunction<Void Function(Pointer<Void>, Bool), void Function(Pointer<Void>, bool)>(
        'mpaint_canvas_end_transform',
      ),
      selectLasso = lib
          .lookupFunction<
            Void Function(Pointer<Void>, Pointer<Float>, Size, Uint32),
            void Function(Pointer<Void>, Pointer<Float>, int, int)
          >('mpaint_canvas_select_lasso'),
      select = lib.lookupFunction<Void Function(Pointer<Void>, Uint32), void Function(Pointer<Void>, int)>(
        'mpaint_canvas_select',
      ),
      selectionBounds = lib
          .lookupFunction<Bool Function(Pointer<Void>, Pointer<Uint32>), bool Function(Pointer<Void>, Pointer<Uint32>)>(
            'mpaint_canvas_selection_bounds',
          ),
      duplicateLayer = lib.lookupFunction<Uint64 Function(Pointer<Void>, Uint64), int Function(Pointer<Void>, int)>(
        'mpaint_canvas_duplicate_layer',
      ),
      background = lib.lookupFunction<Uint32 Function(Pointer<Void>), int Function(Pointer<Void>)>(
        'mpaint_canvas_background',
      ),
      setBackground = lib.lookupFunction<Void Function(Pointer<Void>, Uint32), void Function(Pointer<Void>, int)>(
        'mpaint_canvas_set_background',
      ),
      setBrushValues = lib
          .lookupFunction<
            Void Function(Pointer<Void>, Pointer<MpBrush>),
            void Function(Pointer<Void>, Pointer<MpBrush>)
          >('mpaint_canvas_set_brush_values'),
      brushPresetCount = lib.lookupFunction<Uint32 Function(), int Function()>('mpaint_brush_preset_count'),
      brushPreset = lib
          .lookupFunction<
            Size Function(Uint32, Pointer<MpBrush>, Pointer<Uint32>, Pointer<Utf8>, Size),
            int Function(int, Pointer<MpBrush>, Pointer<Uint32>, Pointer<Utf8>, int)
          >('mpaint_brush_preset'),
      setGuides = lib
          .lookupFunction<
            Void Function(Pointer<Void>, Uint32, Float, Float, Float, Float, Bool),
            void Function(Pointer<Void>, int, double, double, double, double, bool)
          >('mpaint_canvas_set_guides'),
      setLayerFlags = lib
          .lookupFunction<
            Void Function(Pointer<Void>, Uint64, Bool, Bool),
            void Function(Pointer<Void>, int, bool, bool)
          >('mpaint_canvas_set_layer_flags'),
      setLayerMaskGroup = lib
          .lookupFunction<
            Void Function(Pointer<Void>, Uint64, Bool, Uint32),
            void Function(Pointer<Void>, int, bool, int)
          >('mpaint_canvas_set_layer_mask_group'),
      groupCount = lib.lookupFunction<Uint32 Function(Pointer<Void>), int Function(Pointer<Void>)>(
        'mpaint_canvas_group_count',
      ),
      groupAt = lib
          .lookupFunction<
            Bool Function(Pointer<Void>, Uint32, Pointer<MpGroup>),
            bool Function(Pointer<Void>, int, Pointer<MpGroup>)
          >('mpaint_canvas_group_at'),
      groupName = lib
          .lookupFunction<
            Size Function(Pointer<Void>, Uint32, Pointer<Utf8>, Size),
            int Function(Pointer<Void>, int, Pointer<Utf8>, int)
          >('mpaint_canvas_group_name'),
      setGroups = lib
          .lookupFunction<
            Void Function(Pointer<Void>, Pointer<MpGroup>, Size, Pointer<Utf8>, Pointer<UintPtr>),
            void Function(Pointer<Void>, Pointer<MpGroup>, int, Pointer<Utf8>, Pointer<UintPtr>)
          >('mpaint_canvas_set_groups'),
      setSymmetry = lib
          .lookupFunction<
            Void Function(Pointer<Void>, Uint32, Uint32, Float, Float),
            void Function(Pointer<Void>, int, int, double, double)
          >('mpaint_canvas_set_symmetry'),
      snapShape = lib.lookupFunction<Uint32 Function(Pointer<Void>), int Function(Pointer<Void>)>(
        'mpaint_canvas_snap_shape',
      ),
      setMemoryBudget = lib.lookupFunction<Void Function(Pointer<Void>, Uint64), void Function(Pointer<Void>, int)>(
        'mpaint_canvas_set_memory_budget',
      ),
      memory = lib
          .lookupFunction<
            Bool Function(Pointer<Void>, Pointer<Uint64>, Pointer<Uint64>),
            bool Function(Pointer<Void>, Pointer<Uint64>, Pointer<Uint64>)
          >('mpaint_canvas_memory'),
      setPrediction = lib.lookupFunction<Void Function(Pointer<Void>, Float), void Function(Pointer<Void>, double)>(
        'mpaint_canvas_set_prediction',
      ),
      clearSelected = lib.lookupFunction<Void Function(Pointer<Void>, Uint64), void Function(Pointer<Void>, int)>(
        'mpaint_canvas_clear_selected',
      ),
      fill = lib
          .lookupFunction<
            Void Function(Pointer<Void>, Uint64, Float, Float, Uint32, Bool),
            void Function(Pointer<Void>, int, double, double, int, bool)
          >('mpaint_canvas_fill'),
      applyFilter = lib
          .lookupFunction<
            Void Function(Pointer<Void>, Uint64, Uint32, Pointer<Float>, Size),
            void Function(Pointer<Void>, int, int, Pointer<Float>, int)
          >('mpaint_canvas_apply_filter'),
      fillGradient = lib
          .lookupFunction<
            Void Function(Pointer<Void>, Uint64, Uint32, Float, Float, Float, Float, Uint32, Uint32),
            void Function(Pointer<Void>, int, int, double, double, double, double, int, int)
          >('mpaint_canvas_fill_gradient'),
      pasteRgba = lib
          .lookupFunction<
            Void Function(Pointer<Void>, Uint64, Int32, Int32, Uint32, Uint32, Pointer<Uint8>, Size),
            void Function(Pointer<Void>, int, int, int, int, int, Pointer<Uint8>, int)
          >('mpaint_canvas_paste_rgba'),
      selectWand = lib
          .lookupFunction<
            Void Function(Pointer<Void>, Uint64, Float, Float, Uint32, Bool, Uint32),
            void Function(Pointer<Void>, int, double, double, int, bool, int)
          >('mpaint_canvas_select_wand'),
      selectColorRange = lib
          .lookupFunction<
            Void Function(Pointer<Void>, Uint64, Float, Float, Uint32, Bool, Uint32),
            void Function(Pointer<Void>, int, double, double, int, bool, int)
          >('mpaint_canvas_select_color_range'),
      exportLayers = lib
          .lookupFunction<
            Bool Function(Pointer<Void>, Pointer<Utf8>, Size),
            bool Function(Pointer<Void>, Pointer<Utf8>, int)
          >('mpaint_canvas_export_layers'),
      exportVector = lib
          .lookupFunction<
            Bool Function(Pointer<Void>, Pointer<Utf8>, Size, Bool),
            bool Function(Pointer<Void>, Pointer<Utf8>, int, bool)
          >('mpaint_canvas_export_vector'),
      setBrushTip = lib
          .lookupFunction<
            Bool Function(Pointer<Void>, Uint32, Uint32, Pointer<Uint8>, Size),
            bool Function(Pointer<Void>, int, int, Pointer<Uint8>, int)
          >('mpaint_canvas_set_brush_tip'),
      printProofNew = lib
          .lookupFunction<Pointer<Void> Function(Pointer<Uint8>, Size), Pointer<Void> Function(Pointer<Uint8>, int)>(
            'mpaint_print_proof_new',
          ),
      printProofFree = lib.lookupFunction<Void Function(Pointer<Void>), void Function(Pointer<Void>)>(
        'mpaint_print_proof_free',
      ),
      printProofName = lib
          .lookupFunction<
            Size Function(Pointer<Void>, Pointer<Utf8>, Size),
            int Function(Pointer<Void>, Pointer<Utf8>, int)
          >('mpaint_print_proof_name'),
      printProofApply = lib
          .lookupFunction<
            Float Function(Pointer<Void>, Pointer<Uint8>, Size, Pointer<Uint8>, Pointer<Uint8>),
            double Function(Pointer<Void>, Pointer<Uint8>, int, Pointer<Uint8>, Pointer<Uint8>)
          >('mpaint_print_proof_apply'),
      printProofCmyk = lib
          .lookupFunction<
            Int32 Function(Pointer<Void>, Uint32, Pointer<Float>),
            int Function(Pointer<Void>, int, Pointer<Float>)
          >('mpaint_print_proof_cmyk'),
      printProofTiff = lib
          .lookupFunction<
            Size Function(Pointer<Void>, Pointer<Uint8>, Uint32, Uint32, Uint32, Pointer<Uint8>, Size),
            int Function(Pointer<Void>, Pointer<Uint8>, int, int, int, Pointer<Uint8>, int)
          >('mpaint_print_proof_tiff'),
      importBrushes = lib
          .lookupFunction<
            Size Function(Pointer<Uint8>, Size, Pointer<Uint8>, Size),
            int Function(Pointer<Uint8>, int, Pointer<Uint8>, int)
          >('mpaint_import_brushes'),
      setFillGap = lib.lookupFunction<Void Function(Pointer<Void>, Uint32), void Function(Pointer<Void>, int)>(
        'mpaint_canvas_set_fill_gap',
      ),
      featherSelection = lib.lookupFunction<Void Function(Pointer<Void>, Float), void Function(Pointer<Void>, double)>(
        'mpaint_canvas_feather_selection',
      ),
      setGuidePoints = lib
          .lookupFunction<
            Void Function(Pointer<Void>, Uint32, Float, Pointer<Float>, Size, Bool),
            void Function(Pointer<Void>, int, double, Pointer<Float>, int, bool)
          >('mpaint_canvas_set_guide_points'),
      liquifyBegin = lib.lookupFunction<Bool Function(Pointer<Void>, Uint64), bool Function(Pointer<Void>, int)>(
        'mpaint_canvas_liquify_begin',
      ),
      liquify = lib
          .lookupFunction<
            Void Function(Pointer<Void>, Float, Float, Float, Float, Float, Float, Uint32),
            void Function(Pointer<Void>, double, double, double, double, double, double, int)
          >('mpaint_canvas_liquify'),
      setPixelView = lib.lookupFunction<Void Function(Pointer<Void>, Bool), void Function(Pointer<Void>, bool)>(
        'mpaint_canvas_set_pixel_view',
      ),
      liquifyWarp = lib
          .lookupFunction<
            Bool Function(Pointer<Void>, Uint32, Uint32, Uint32, Pointer<Float>, Size),
            bool Function(Pointer<Void>, int, int, int, Pointer<Float>, int)
          >('mpaint_canvas_liquify_warp'),
      liquifyEnd = lib.lookupFunction<Void Function(Pointer<Void>, Bool), void Function(Pointer<Void>, bool)>(
        'mpaint_canvas_liquify_end',
      ),
      selectionOutline = lib
          .lookupFunction<
            Size Function(Pointer<Void>, Pointer<Float>, Size),
            int Function(Pointer<Void>, Pointer<Float>, int)
          >('mpaint_canvas_selection_outline'),
      beginSmudge = lib.lookupFunction<Void Function(Pointer<Void>, Uint64), void Function(Pointer<Void>, int)>(
        'mpaint_canvas_begin_smudge',
      ),
      beginWet = lib
          .lookupFunction<Void Function(Pointer<Void>, Uint64, Float), void Function(Pointer<Void>, int, double)>(
            'mpaint_canvas_begin_wet',
          ),
      beginClone = lib
          .lookupFunction<
            Void Function(Pointer<Void>, Uint64, Float, Float),
            void Function(Pointer<Void>, int, double, double)
          >('mpaint_canvas_begin_clone'),
      setWrap = lib.lookupFunction<Void Function(Pointer<Void>, Bool), void Function(Pointer<Void>, bool)>(
        'mpaint_canvas_set_wrap',
      ),
      undo = lib.lookupFunction<Void Function(Pointer<Void>), void Function(Pointer<Void>)>('mpaint_canvas_undo'),
      redo = lib.lookupFunction<Void Function(Pointer<Void>), void Function(Pointer<Void>)>('mpaint_canvas_redo'),
      setHistoryLimit = lib.lookupFunction<Void Function(Pointer<Void>, Uint32), void Function(Pointer<Void>, int)>(
        'mpaint_canvas_set_history_limit',
      ),
      layerCount = lib.lookupFunction<Uint32 Function(Pointer<Void>), int Function(Pointer<Void>)>(
        'mpaint_canvas_layer_count',
      ),
      layerAt = lib
          .lookupFunction<
            Bool Function(Pointer<Void>, Uint32, Pointer<MpLayer>),
            bool Function(Pointer<Void>, int, Pointer<MpLayer>)
          >('mpaint_canvas_layer_at'),
      addLayer = lib.lookupFunction<Uint64 Function(Pointer<Void>, Uint32), int Function(Pointer<Void>, int)>(
        'mpaint_canvas_add_layer',
      ),
      removeLayer = lib.lookupFunction<Void Function(Pointer<Void>, Uint64), void Function(Pointer<Void>, int)>(
        'mpaint_canvas_remove_layer',
      ),
      moveLayer = lib
          .lookupFunction<Void Function(Pointer<Void>, Uint64, Uint32), void Function(Pointer<Void>, int, int)>(
            'mpaint_canvas_move_layer',
          ),
      setLayerProps = lib
          .lookupFunction<
            Void Function(Pointer<Void>, Uint64, Float, Bool, Uint32, Bool),
            void Function(Pointer<Void>, int, double, bool, int, bool)
          >('mpaint_canvas_set_layer_props'),
      recordLayerProps = lib
          .lookupFunction<
            Void Function(Pointer<Void>, Uint64, Float, Bool, Uint32),
            void Function(Pointer<Void>, int, double, bool, int)
          >('mpaint_canvas_record_layer_props'),
      endStroke = lib.lookupFunction<Void Function(Pointer<Void>), void Function(Pointer<Void>)>(
        'mpaint_canvas_end_stroke',
      ),
      cancelStroke = lib.lookupFunction<Void Function(Pointer<Void>), void Function(Pointer<Void>)>(
        'mpaint_canvas_cancel_stroke',
      ),
      clearLayer = lib.lookupFunction<Void Function(Pointer<Void>, Uint64), void Function(Pointer<Void>, int)>(
        'mpaint_canvas_clear_layer',
      ),
      setView = lib
          .lookupFunction<
            Void Function(Pointer<Void>, Float, Float, Float, Float, Float, Float),
            void Function(Pointer<Void>, double, double, double, double, double, double)
          >('mpaint_canvas_set_view'),
      setDeskColor = lib.lookupFunction<Void Function(Pointer<Void>, Uint32), void Function(Pointer<Void>, int)>(
        'mpaint_canvas_set_desk_color',
      ),
      redraw = lib.lookupFunction<Void Function(Pointer<Void>), void Function(Pointer<Void>)>('mpaint_canvas_redraw'),
      stats = lib
          .lookupFunction<
            Bool Function(Pointer<Void>, Pointer<MpStats>),
            bool Function(Pointer<Void>, Pointer<MpStats>)
          >('mpaint_canvas_stats'),
      snapshot = lib
          .lookupFunction<
            Bool Function(Pointer<Void>, Pointer<Uint8>, Size),
            bool Function(Pointer<Void>, Pointer<Uint8>, int)
          >('mpaint_canvas_snapshot_rgba'),
      detach = lib.lookupFunction<Void Function(Pointer<Void>), void Function(Pointer<Void>)>('mpaint_canvas_detach'),
      canvasOpen = lib
          .lookupFunction<
            Pointer<Void> Function(Pointer<Void>, Pointer<Utf8>, Size),
            Pointer<Void> Function(Pointer<Void>, Pointer<Utf8>, int)
          >('mpaint_canvas_open'),
      startTimelapse = lib
          .lookupFunction<
            Int64 Function(Pointer<Void>, Pointer<Utf8>, Size, Uint32),
            int Function(Pointer<Void>, Pointer<Utf8>, int, int)
          >('mpaint_canvas_start_timelapse'),
      stopTimelapse = lib.lookupFunction<Int64 Function(Pointer<Void>), int Function(Pointer<Void>)>(
        'mpaint_canvas_stop_timelapse',
      ),
      canvasSave = lib
          .lookupFunction<
            Bool Function(Pointer<Void>, Pointer<Utf8>, Size, Bool),
            bool Function(Pointer<Void>, Pointer<Utf8>, int, bool)
          >('mpaint_canvas_save'),
      setFrames = lib
          .lookupFunction<
            Void Function(Pointer<Void>, Pointer<Uint64>, Pointer<Float>, Pointer<Float>, Size),
            void Function(Pointer<Void>, Pointer<Uint64>, Pointer<Float>, Pointer<Float>, int)
          >('mpaint_canvas_set_frames'),
      exportAnimation = lib
          .lookupFunction<
            Int32 Function(
              Pointer<Void>,
              Pointer<Utf8>,
              Size,
              Pointer<Uint64>,
              Size,
              Pointer<Uint64>,
              Size,
              Float,
              Uint32,
            ),
            int Function(Pointer<Void>, Pointer<Utf8>, int, Pointer<Uint64>, int, Pointer<Uint64>, int, double, int)
          >('mpaint_canvas_export_animation'),
      canvasSize = lib
          .lookupFunction<
            Bool Function(Pointer<Void>, Pointer<Uint32>, Pointer<Uint32>),
            bool Function(Pointer<Void>, Pointer<Uint32>, Pointer<Uint32>)
          >('mpaint_canvas_size'),
      layerName = lib
          .lookupFunction<
            Size Function(Pointer<Void>, Uint64, Pointer<Utf8>, Size),
            int Function(Pointer<Void>, int, Pointer<Utf8>, int)
          >('mpaint_canvas_layer_name'),
      appNotes = lib
          .lookupFunction<
            Size Function(Pointer<Void>, Pointer<Utf8>, Size),
            int Function(Pointer<Void>, Pointer<Utf8>, int)
          >('mpaint_canvas_app_notes'),
      setStrokeLayer = lib
          .lookupFunction<Bool Function(Pointer<Void>, Uint64, Bool), bool Function(Pointer<Void>, int, bool)>(
            'mpaint_canvas_set_stroke_layer',
          ),
      isAdjustmentLayer = lib.lookupFunction<Bool Function(Pointer<Void>, Uint64), bool Function(Pointer<Void>, int)>(
        'mpaint_canvas_is_adjustment_layer',
      ),
      setAdjustment = lib
          .lookupFunction<
            Bool Function(Pointer<Void>, Uint64, Uint32, Pointer<Float>, Size, Bool),
            bool Function(Pointer<Void>, int, int, Pointer<Float>, int, bool)
          >('mpaint_canvas_set_adjustment'),
      adjustment = lib
          .lookupFunction<
            Uint32 Function(Pointer<Void>, Uint64, Pointer<Float>, Size, Pointer<Size>),
            int Function(Pointer<Void>, int, Pointer<Float>, int, Pointer<Size>)
          >('mpaint_canvas_adjustment'),
      isStrokeLayer = lib.lookupFunction<Bool Function(Pointer<Void>, Uint64), bool Function(Pointer<Void>, int)>(
        'mpaint_canvas_is_stroke_layer',
      ),
      editStrokes = lib
          .lookupFunction<
            Bool Function(Pointer<Void>, Uint64, Uint32, Pointer<Uint32>, Size, Pointer<Float>),
            bool Function(Pointer<Void>, int, int, Pointer<Uint32>, int, Pointer<Float>)
          >('mpaint_canvas_edit_strokes'),
      strokeOutlines = lib
          .lookupFunction<
            Size Function(Pointer<Void>, Uint64, Uint32, Pointer<Float>, Size),
            int Function(Pointer<Void>, int, int, Pointer<Float>, int)
          >('mpaint_canvas_stroke_outlines'),
      strokeAt = lib
          .lookupFunction<
            Int32 Function(Pointer<Void>, Uint64, Float, Float, Float),
            int Function(Pointer<Void>, int, double, double, double)
          >('mpaint_canvas_stroke_at'),
      strokesInLasso = lib
          .lookupFunction<
            Size Function(Pointer<Void>, Uint64, Pointer<Float>, Size, Pointer<Uint32>, Size),
            int Function(Pointer<Void>, int, Pointer<Float>, int, Pointer<Uint32>, int)
          >('mpaint_canvas_strokes_in_lasso'),
      setAppNotes = lib
          .lookupFunction<
            Void Function(Pointer<Void>, Pointer<Utf8>, Size),
            void Function(Pointer<Void>, Pointer<Utf8>, int)
          >('mpaint_canvas_set_app_notes'),
      setLayerName = lib
          .lookupFunction<
            Void Function(Pointer<Void>, Uint64, Pointer<Utf8>, Size),
            void Function(Pointer<Void>, int, Pointer<Utf8>, int)
          >('mpaint_canvas_set_layer_name');

  static Native? _instance;
  static Native get instance => _instance ??= Native._(_open());

  final int Function() apiVersion;
  final int Function(Pointer<Utf8>, int) lastError;
  final Pointer<Void> Function() engineNew;
  final void Function(Pointer<Void>) engineFree;
  final int Function(Pointer<Void>, Pointer<Utf8>, int) engineAdapterName;
  final Pointer<Void> Function(Pointer<Void>, int, int, int) canvasNew;
  final void Function(Pointer<Void>) canvasFree;
  final bool Function(Pointer<Void>, int) setBrushPreset;
  final void Function(
    Pointer<Void>,
    double,
    double,
    double,
    double,
    double,
    double,
    double,
    double,
    double,
    double,
    double,
    double,
    double,
    double,
    double,
  )
  setBrush;
  final void Function(Pointer<Void>, int) setColor;
  final void Function(Pointer<Void>, int) beginStroke;
  final void Function(Pointer<Void>, Pointer<Float>, int) pushSamples;
  final void Function(Pointer<Void>, int) beginErase;
  final void Function(Pointer<Void>, int) beginSmudge;
  final void Function(Pointer<Void>, int, double, double) beginClone;
  final void Function(Pointer<Void>, int, double) beginWet;
  final void Function(Pointer<Void>, int, double, double, int, bool, int) selectColorRange;
  final void Function(Pointer<Void>, int) setFillGap;
  final bool Function(Pointer<Void>, int, int, Pointer<Uint8>, int) setBrushTip;
  final int Function(Pointer<Uint8>, int, Pointer<Uint8>, int) importBrushes;
  final Pointer<Void> Function(Pointer<Uint8>, int) printProofNew;
  final void Function(Pointer<Void>) printProofFree;
  final int Function(Pointer<Void>, Pointer<Utf8>, int) printProofName;
  final double Function(Pointer<Void>, Pointer<Uint8>, int, Pointer<Uint8>, Pointer<Uint8>) printProofApply;
  final int Function(Pointer<Void>, int, Pointer<Float>) printProofCmyk;
  final int Function(Pointer<Void>, Pointer<Uint8>, int, int, int, Pointer<Uint8>, int) printProofTiff;
  final bool Function(Pointer<Void>, int) isAdjustmentLayer;
  final bool Function(Pointer<Void>, int, int, Pointer<Float>, int, bool) setAdjustment;
  final int Function(Pointer<Void>, int, Pointer<Float>, int, Pointer<Size>) adjustment;
  final bool Function(Pointer<Void>, Pointer<Utf8>, int) exportLayers;
  final bool Function(Pointer<Void>, Pointer<Utf8>, int, bool) exportVector;
  final void Function(Pointer<Void>, bool) setWrap;
  final int Function(Pointer<Void>, Pointer<Utf8>, int) appNotes;
  final void Function(Pointer<Void>, Pointer<Utf8>, int) setAppNotes;
  final bool Function(Pointer<Void>, int, bool) setStrokeLayer;
  final bool Function(Pointer<Void>, int) isStrokeLayer;
  final bool Function(Pointer<Void>, int, int, Pointer<Uint32>, int, Pointer<Float>) editStrokes;
  final int Function(Pointer<Void>, int, int, Pointer<Float>, int) strokeOutlines;
  final int Function(Pointer<Void>, int, double, double, double) strokeAt;
  final int Function(Pointer<Void>, int, Pointer<Float>, int, Pointer<Uint32>, int) strokesInLasso;
  final void Function(Pointer<Void>, int, double, double, int, bool) fill;
  final void Function(Pointer<Void>, int, int, Pointer<Float>, int) applyFilter;
  final void Function(Pointer<Void>, int, int, double, double, double, double, int, int) fillGradient;
  final void Function(Pointer<Void>, int, int, int, int, int, Pointer<Uint8>, int) pasteRgba;
  final void Function(Pointer<Void>, int, double, double, int, bool, int) selectWand;
  final void Function(Pointer<Void>, double) featherSelection;
  final void Function(Pointer<Void>, int, double, Pointer<Float>, int, bool) setGuidePoints;
  final bool Function(Pointer<Void>, int) liquifyBegin;
  final void Function(Pointer<Void>, double, double, double, double, double, double, int) liquify;
  final void Function(Pointer<Void>, bool) liquifyEnd;
  final bool Function(Pointer<Void>, int, int, int, Pointer<Float>, int) liquifyWarp;
  final void Function(Pointer<Void>, bool) setPixelView;
  final int Function(Pointer<Void>, Pointer<Float>, int) selectionOutline;
  final void Function(Pointer<Void>, int) beginTransform;
  final void Function(Pointer<Void>, double, double, double, double, double, double) setTransform;
  final void Function(Pointer<Void>, bool) endTransform;
  final void Function(Pointer<Void>, Pointer<Float>, int, int) selectLasso;
  final void Function(Pointer<Void>, int) select;
  final bool Function(Pointer<Void>, Pointer<Uint32>) selectionBounds;
  final void Function(Pointer<Void>, int) clearSelected;
  final int Function(Pointer<Void>, int) duplicateLayer;
  final int Function(Pointer<Void>) background;
  final void Function(Pointer<Void>, int) setBackground;
  final void Function(Pointer<Void>, double) setPrediction;
  final void Function(Pointer<Void>, int) setMemoryBudget;
  final int Function(Pointer<Void>) snapShape;
  final void Function(Pointer<Void>, int, int, double, double) setSymmetry;
  final void Function(Pointer<Void>, int, bool, bool) setLayerFlags;
  final void Function(Pointer<Void>, int, bool, int) setLayerMaskGroup;
  final int Function(Pointer<Void>) groupCount;
  final bool Function(Pointer<Void>, int, Pointer<MpGroup>) groupAt;
  final int Function(Pointer<Void>, int, Pointer<Utf8>, int) groupName;
  final void Function(Pointer<Void>, Pointer<MpGroup>, int, Pointer<Utf8>, Pointer<UintPtr>) setGroups;
  final void Function(Pointer<Void>, int, double, double, double, double, bool) setGuides;
  final int Function(Pointer<Void>, Pointer<Utf8>, int, int) startTimelapse;
  final int Function(Pointer<Void>) stopTimelapse;
  final void Function(Pointer<Void>, Pointer<MpBrush>) setBrushValues;
  final int Function() brushPresetCount;
  final int Function(int, Pointer<MpBrush>, Pointer<Uint32>, Pointer<Utf8>, int) brushPreset;
  final bool Function(Pointer<Void>, Pointer<Uint64>, Pointer<Uint64>) memory;
  final bool Function(Pointer<Void>, double, double, Pointer<Uint32>) pickColor;
  final void Function(Pointer<Void>) undo;
  final void Function(Pointer<Void>) redo;
  final void Function(Pointer<Void>, int) setHistoryLimit;
  final int Function(Pointer<Void>) layerCount;
  final bool Function(Pointer<Void>, int, Pointer<MpLayer>) layerAt;
  final int Function(Pointer<Void>, int) addLayer;
  final void Function(Pointer<Void>, int) removeLayer;
  final void Function(Pointer<Void>, int, int) moveLayer;
  final void Function(Pointer<Void>, int, double, bool, int, bool) setLayerProps;
  final void Function(Pointer<Void>, int, double, bool, int) recordLayerProps;
  final void Function(Pointer<Void>) endStroke;
  final void Function(Pointer<Void>) cancelStroke;
  final void Function(Pointer<Void>, int) clearLayer;
  final void Function(Pointer<Void>, double, double, double, double, double, double) setView;
  final void Function(Pointer<Void>, int) setDeskColor;
  final void Function(Pointer<Void>) redraw;
  final bool Function(Pointer<Void>, Pointer<MpStats>) stats;
  final bool Function(Pointer<Void>, Pointer<Uint8>, int) snapshot;
  final void Function(Pointer<Void>) detach;
  final Pointer<Void> Function(Pointer<Void>, Pointer<Utf8>, int) canvasOpen;
  final bool Function(Pointer<Void>, Pointer<Utf8>, int, bool) canvasSave;
  final void Function(Pointer<Void>, Pointer<Uint64>, Pointer<Float>, Pointer<Float>, int) setFrames;
  final int Function(Pointer<Void>, Pointer<Utf8>, int, Pointer<Uint64>, int, Pointer<Uint64>, int, double, int)
  exportAnimation;
  final bool Function(Pointer<Void>, Pointer<Uint32>, Pointer<Uint32>) canvasSize;
  final int Function(Pointer<Void>, int, Pointer<Utf8>, int) layerName;
  final void Function(Pointer<Void>, int, Pointer<Utf8>, int) setLayerName;

  /// Calls [f] with [s] as UTF-8 bytes in native memory and its length.
  T withUtf8<T>(String s, T Function(Pointer<Utf8> p, int len) f) {
    final units = utf8Encode(s);
    final p = calloc<Uint8>(units.length + 1);
    try {
      p.asTypedList(units.length).setAll(0, units);
      return f(p.cast(), units.length);
    } finally {
      calloc.free(p);
    }
  }

  /// Reads a string of any length from a C call that copies it into a
  /// buffer and returns its full length.
  String readLong(int Function(Pointer<Utf8>, int) f) {
    var size = 256;
    while (true) {
      final buf = calloc<Uint8>(size);
      try {
        final n = f(buf.cast(), size);
        if (n < size) return buf.cast<Utf8>().toDartString(length: n);
        size = n + 1;
      } finally {
        calloc.free(buf);
      }
    }
  }

  String readString(int Function(Pointer<Utf8>, int) f) {
    final buf = calloc<Uint8>(512);
    try {
      f(buf.cast(), 512);
      return buf.cast<Utf8>().toDartString();
    } finally {
      calloc.free(buf);
    }
  }

  String get error => readString(lastError);
}

Uint8List utf8Encode(String s) => Uint8List.fromList(utf8.encode(s));
