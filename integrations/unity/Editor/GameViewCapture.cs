using System;
using System.Collections.Generic;
using System.IO;
using System.Reflection;
using System.Text;
using UnityEditor;
using UnityEditor.Recorder;
using UnityEditor.Recorder.Encoder;
using UnityEditor.Recorder.Input;
using UnityEngine;
using UnityEngine.Rendering;
using Object = UnityEngine.Object;

namespace Stylus
{
    /// <summary>
    /// Latches dispatched pointer marks at the Recorder frame boundary in Play Mode
    /// </summary>
    public static class GameViewCapture
    {
        public static bool Active => s_Controller != null;

        public static bool Ready => Active && FrameCount > 0 && s_Controller.IsRecording();

        public static int FrameCount { get; private set; }

        public static string Status { get; private set; } = "idle";

        public static bool Begin(string directory, int fps = 30)
        {
            if (Active)
            {
                return false;
            }

            PlayModeWindow.GetRenderingResolution(out var width, out var height);
            if (string.IsNullOrEmpty(directory) || !Application.isPlaying || EditorApplication.isPaused || Time.timeScale != 1 ||
                fps < 1 || fps > 120 || width == 0 || height == 0 || width % 2 != 0 || height % 2 != 0 ||
                !Path.IsPathFullyQualified(directory) || Directory.Exists(directory) || File.Exists(directory))
            {
                Status = "Require Play Mode at normal speed, even dimensions, 1-120 fps and a new absolute directory";
                return false;
            }

            s_Directory = directory;
            Directory.CreateDirectory(directory);
            FrameCount = 0;
            s_Count = 0;
            s_Through = 0;
            s_Captured = 0;
            s_Frames = new StringBuilder("frame,ticks,through\n");
            s_Marks = new StringBuilder("kind,x,y,cursor,visible\n");
            s_Background = Application.runInBackground;
            s_Settings = ScriptableObject.CreateInstance<RecorderControllerSettings>();
            s_Controller = new RecorderController(s_Settings);
            bool started = false;
            try
            {
                s_Movie = ScriptableObject.CreateInstance<MovieRecorderSettings>();
                s_Movie.name = "Stylus Game View";
                s_Movie.Enabled = true;
                s_Movie.EncoderSettings = new CoreEncoderSettings { Codec = CoreEncoderSettings.OutputCodec.MP4 };
                s_Movie.CaptureAudio = false;
                s_Movie.CaptureAlpha = false;
                s_Movie.ImageInputSettings = new GameViewInputSettings();
                s_Movie.OutputFile = Path.Combine(directory, "video");
                s_Settings.AddRecorderSettings(s_Movie);
                s_Settings.SetRecordModeToManual();
                s_Settings.ExitPlayMode = false;
                s_Settings.FrameRate = fps;
                s_Settings.CapFrameRate = false;
                s_Settings.FrameRatePlayback = FrameRatePlayback.Variable;
                s_Controller.PrepareRecording();
                if (!Bind() || !s_Controller.StartRecording())
                {
                    return false;
                }

                Status = "warming up";
                s_LastFrame = EditorApplication.timeSinceStartup;
                EditorApplication.update += Watch;
                EditorApplication.playModeStateChanged += OnPlayMode;
                AssemblyReloadEvents.beforeAssemblyReload += Abort;
                EditorApplication.quitting += Abort;
                started = true;
                return true;
            }
            finally
            {
                if (!started)
                {
                    Abort();
                }
            }
        }

        public static bool Mark(string kind, float x, float y, string cursor = null, bool? visible = null)
        {
            if (!Ready || !(x >= 0 && x <= 1 && y >= 0 && y <= 1) ||
                (kind != "move" && kind != "click" && kind != "double_click" && kind != "refused") ||
                (cursor != null && (string.IsNullOrWhiteSpace(cursor) || cursor.IndexOfAny(s_InvalidCursorChars) >= 0)))
            {
                return false;
            }

            var cursorCell = cursor ?? string.Empty;
            var visibleCell = visible.HasValue ? (visible.Value ? "true" : "false") : string.Empty;
            s_Marks.AppendLine(FormattableString.Invariant($"{kind},{x:R},{y:R},{cursorCell},{visibleCell}"));
            s_Count++;
            return true;
        }

        public static bool End()
        {
            if (!Ready || s_Count != s_Captured)
            {
                return false;
            }

            var marks = s_Marks;
            var frames = s_Frames;
            Close();
            File.WriteAllText(Path.Combine(s_Directory, "marks.csv"), marks.ToString());
            File.WriteAllText(Path.Combine(s_Directory, "frames.csv"), frames.ToString());
            Status = "captured";
            return true;
        }

        public static void Abort()
        {
            if (Active)
            {
                Status = "aborted";
                Close();
            }
        }

        // Recorder 4.0.3 exposes neither the capture boundary nor the timestamp on its controller.
        private static bool Bind()
        {
            const BindingFlags flags = BindingFlags.NonPublic | BindingFlags.Instance;
            var sessions = typeof(RecorderController).GetField("m_RecordingSessions", flags)?.GetValue(s_Controller)
                as List<RecordingSession>;
            if (sessions == null || sessions.Count != 1)
            {
                return false;
            }

            var session = sessions[0];
            var component = typeof(RecordingSession).GetField("recorderComponent", flags)?.GetValue(session);
            var request = component?.GetType().GetField("ShouldRequestFrameCb");
            var ready = component?.GetType().GetField("FrameReadyCb");
            if (request?.GetValue(component) is not Func<bool> previous || ready?.FieldType != typeof(Action))
            {
                return false;
            }

            request.SetValue(component, new Func<bool>(() =>
            {
                if (!previous())
                {
                    return false;
                }

                s_Through = s_Count;
                return true;
            }));
            var callback = (Action)ready.GetValue(component);
            callback += () =>
            {
                long ticks = (long)((double)session.recorderTime * TimeSpan.TicksPerSecond);
                s_Frames.AppendLine(FormattableString.Invariant($"{Time.frameCount},{ticks},{s_Through}"));
                s_Captured = s_Through;
                FrameCount++;
                s_LastFrame = EditorApplication.timeSinceStartup;
                Status = "recording";
            };
            ready.SetValue(component, callback);
            return true;
        }

        private static void Watch()
        {
            // End can run earlier in the same update's invocation list.
            if (!Active)
            {
                return;
            }

            if (EditorApplication.isPaused || !s_Controller.IsRecording() || (FrameCount > 0 && Time.timeScale != 1) ||
                EditorApplication.timeSinceStartup - s_LastFrame > 10)
            {
                Abort();
            }
        }

        private static void OnPlayMode(PlayModeStateChange state)
        {
            if (state == PlayModeStateChange.ExitingPlayMode)
            {
                Abort();
            }
        }

        private static void Close()
        {
            EditorApplication.update -= Watch;
            EditorApplication.playModeStateChanged -= OnPlayMode;
            AssemblyReloadEvents.beforeAssemblyReload -= Abort;
            EditorApplication.quitting -= Abort;
            try
            {
                if (s_Controller.IsRecording() && SystemInfo.supportsAsyncGPUReadback)
                {
                    AsyncGPUReadback.WaitAllRequests();
                }
            }
            finally
            {
                try
                {
                    s_Controller.StopRecording();
                }
                finally
                {
                    s_Controller = null;
                    s_Marks = null;
                    s_Frames = null;
                    Application.runInBackground = s_Background;
                    Object.Destroy(s_Movie);
                    Object.Destroy(s_Settings);
                }
            }
        }

        private static RecorderController s_Controller;

        private static RecorderControllerSettings s_Settings;

        private static MovieRecorderSettings s_Movie;

        private static bool s_Background;

        private static double s_LastFrame;

        private static string s_Directory;

        private static StringBuilder s_Frames;

        private static StringBuilder s_Marks;

        private static int s_Count;

        private static int s_Through;

        private static readonly char[] s_InvalidCursorChars = { ',', '\r', '\n', '"' };

        private static int s_Captured;
    }
}
