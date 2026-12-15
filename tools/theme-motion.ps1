# Read all animation storyboards defined by vsanimation.h (Windows SDK 10.0.26100).
$ErrorActionPreference = 'Stop'
if (-not ('ExplorerThemeMotion' -as [type])) {
    Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class ExplorerThemeMotion {
    [DllImport("uxtheme",CharSet=CharSet.Unicode)] public static extern IntPtr OpenThemeData(IntPtr window, string name);
    [DllImport("uxtheme")] public static extern int CloseThemeData(IntPtr theme);
    [DllImport("uxtheme")] public static extern int GetThemeAnimationProperty(IntPtr theme,int story,int target,int key,out int value,int bytes,out int size);
    [DllImport("uxtheme")] public static extern int GetThemeAnimationTransform(IntPtr theme,int story,int target,int index,[Out] int[] data,int bytes,out int size);
    [DllImport("uxtheme")] public static extern int GetThemeTimingFunction(IntPtr theme,int id,[Out] byte[] data,int bytes,out int size);
}
'@
}
$stories = ('Expand Collapse Reposition FadeIn FadeOut AddToList DeleteFromList AddToGrid DeleteFromGrid '+
    'AddToSearchGrid DeleteFromSearchGrid AddToSearchList DeleteFromSearchList ShowEdgeUI ShowPanel HideEdgeUI HidePanel '+
    'ShowPopup HidePopup PointerDown PointerUp DragSourceStart DragSourceEnd TransitionContent Reveal Hide DragBetweenEnter '+
    'DragBetweenLeave SwipeSelect SwipeDeselect SwipeReveal EnterPage TransitionPage Crossfade Peek UpdateBadge').Split(' ')
$theme = [ExplorerThemeMotion]::OpenThemeData(0,'ANIMATIONS')
$timing = [ExplorerThemeMotion]::OpenThemeData(0,'TIMINGFUNCTION')
try {
    if (!$theme -or !$timing) { throw 'Windows theme data unavailable' }
    $count = $size = 0
    $data = [int[]]::new(32)
    $curve = [byte[]]::new(64)
    foreach ($story in 1..$stories.Count) {
        foreach ($target in 1..16) {
            if ([ExplorerThemeMotion]::GetThemeAnimationProperty($theme,$story,$target,1,[ref]$count,4,[ref]$size) -ne 0) { continue }
            for ($index = 0; $index -lt $count; $index++) {
                if ([ExplorerThemeMotion]::GetThemeAnimationTransform($theme,$story,$target,$index,$data,128,[ref]$size) -ne 0) { throw 'Invalid transform' }
                $bezier = ''
                if ([ExplorerThemeMotion]::GetThemeTimingFunction($timing,$data[1],$curve,64,[ref]$size) -eq 0 -and $size -ge 20) {
                    $bezier = (4,8,12,16 | ForEach-Object { [BitConverter]::ToSingle($curve,$_).ToString('G6',[cultureinfo]::InvariantCulture) }) -join ' '
                }
                [pscustomobject]@{
                    Story = $stories[$story-1]; Target = $target
                    Transform = @('Translate','Scale','Opacity','Clip')[$data[0]]
                    StartMs = $data[2]; DurationMs = $data[3]; TimingId = $data[1]; Bezier = $bezier
                }
            }
        }
    }
} finally {
    if ($theme) { [void][ExplorerThemeMotion]::CloseThemeData($theme) }
    if ($timing) { [void][ExplorerThemeMotion]::CloseThemeData($timing) }
}
