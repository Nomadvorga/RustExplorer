using System;
using System.Text;
using System.Linq;
using System.Collections.Generic;
using System.Drawing;
using System.Drawing.Imaging;
using System.Runtime.InteropServices;

public static class UiNative {
    public delegate bool Callback(IntPtr h, IntPtr p);
    [StructLayout(LayoutKind.Sequential)] public struct Rect { public int Left, Top, Right, Bottom; }
    [StructLayout(LayoutKind.Sequential)] public struct GuiInfo {
        public int Size, Flags; public IntPtr Active, Focus, Capture, Menu, Move, Caret; public Rect CaretRect;
    }
    [DllImport("user32")] public static extern bool EnumWindows(Callback cb, IntPtr p);
    [DllImport("user32")] public static extern bool EnumChildWindows(IntPtr h, Callback cb, IntPtr p);
    [DllImport("user32")] public static extern bool IsWindowVisible(IntPtr h);
    [DllImport("user32")] public static extern bool IsWindow(IntPtr h);
    [DllImport("user32")] public static extern bool GetWindowRect(IntPtr h, out Rect r);
    [DllImport("user32")] public static extern bool GetClientRect(IntPtr h, out Rect r);
    [DllImport("user32")] public static extern bool ClientToScreen(IntPtr h, ref Point p);
    [DllImport("user32")] public static extern uint GetWindowThreadProcessId(IntPtr h, out int pid);
    [DllImport("user32", CharSet=CharSet.Unicode)] static extern int GetClassName(IntPtr h, StringBuilder s, int n);
    [DllImport("user32", CharSet=CharSet.Unicode)] static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
    [DllImport("user32")] public static extern bool MoveWindow(IntPtr h, int x, int y, int w, int height, bool repaint);
    [DllImport("user32")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
    [DllImport("user32")] static extern IntPtr SendMessage(IntPtr h,uint m,IntPtr w,IntPtr l);
    [DllImport("user32",EntryPoint="SendMessageW",CharSet=CharSet.Unicode)] static extern IntPtr SendMessageText(IntPtr h,uint m,IntPtr w,string text);
    [DllImport("user32",EntryPoint="SendMessageW",CharSet=CharSet.Unicode)] static extern IntPtr SendMessageBuffer(IntPtr h,uint m,IntPtr w,StringBuilder text);
    [DllImport("user32")] public static extern bool PrintWindow(IntPtr h, IntPtr dc, uint flags);
    [DllImport("user32")] static extern bool GetGUIThreadInfo(uint tid, ref GuiInfo info);
    [DllImport("user32")] static extern IntPtr GetWindow(IntPtr h, uint cmd);
    [DllImport("user32")] static extern IntPtr GetAncestor(IntPtr h, uint flags);
    [DllImport("kernel32")] static extern uint GetCurrentThreadId();
    [DllImport("user32")] static extern IntPtr GetThreadDesktop(uint id);
    [DllImport("user32", CharSet=CharSet.Unicode)] static extern bool GetUserObjectInformation(IntPtr h, int n, StringBuilder b, int size, out int needed);
    [DllImport("user32")] static extern bool AttachThreadInput(uint a, uint b, bool attach);
    [DllImport("user32")] static extern bool SetKeyboardState(byte[] keys);
    [DllImport("user32")] static extern IntPtr SetFocus(IntPtr h);
    [DllImport("user32")] static extern IntPtr SetActiveWindow(IntPtr h);
    [DllImport("user32")] public static extern bool GetCursorPos(out System.Drawing.Point p);
    [DllImport("user32")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32")] public static extern IntPtr WindowFromPoint(System.Drawing.Point point);
    static IntPtr inputFrame, pointerWindow;
    static uint keyboardThread;
    static bool keyboardAttached;
    static void RequireHiddenWindow(IntPtr h) {
        int pid; var desktop=Desktop(GetWindowThreadProcessId(h,out pid));
        if(!desktop.StartsWith("RustParity",StringComparison.Ordinal) || desktop!=Desktop())throw new Exception("Window must belong to this hidden test desktop");
    }
    public static string Class(IntPtr h) { var b=new StringBuilder(256); GetClassName(h,b,b.Capacity); return b.ToString(); }
    public static string Title(IntPtr h) { var b=new StringBuilder(1024); GetWindowText(h,b,b.Capacity); return b.ToString(); }
    public static string Desktop(uint id=0) {
        var b=new StringBuilder(256); int needed;
        GetUserObjectInformation(GetThreadDesktop(id==0?GetCurrentThreadId():id),2,b,512,out needed); return b.ToString();
    }
    public static int Owner(IntPtr h) { int pid; GetWindowThreadProcessId(h,out pid); return pid; }
    public static IntPtr Frame(string cls, string title, int pid=0) {
        IntPtr result=IntPtr.Zero;
        EnumWindows((h,p)=>{ if(Class(h)==cls && (title==null || Title(h).Contains(title)) && (pid==0 || Owner(h)==pid)) {
            int owner; if(Desktop(GetWindowThreadProcessId(h,out owner))==Desktop()) {result=h; return false;}
        } return true; },IntPtr.Zero); return result;
    }
    public static Rectangle Bounds(IntPtr h) { Rect r; GetWindowRect(h,out r); return Rectangle.FromLTRB(r.Left,r.Top,r.Right,r.Bottom); }
    public static Rectangle ClientBounds(IntPtr h) { Rect r; GetClientRect(h,out r); var p=System.Drawing.Point.Empty; ClientToScreen(h,ref p); return new Rectangle(p.X,p.Y,r.Right,r.Bottom); }
    public static IntPtr Focus(IntPtr h) { int pid; var i=new GuiInfo(); i.Size=Marshal.SizeOf(i); GetGUIThreadInfo(GetWindowThreadProcessId(h,out pid),ref i); return i.Focus; }
    public static string ThreadState(IntPtr h) { int pid;var i=new GuiInfo();i.Size=Marshal.SizeOf(i);GetGUIThreadInfo(GetWindowThreadProcessId(h,out pid),ref i);return "active="+i.Active+" focus="+i.Focus+" capture="+i.Capture+" foreground="+GetForegroundWindow(); }
    public static string PointerState(IntPtr h) { System.Drawing.Point p;GetCursorPos(out p);var under=WindowFromPoint(p);return "point="+p+" under="+under+" class="+Class(under)+" hit="+SendMessage(h,132,IntPtr.Zero,(IntPtr)((p.Y<<16)|(p.X&65535)))+" bounds="+Bounds(h)+" client="+ClientBounds(h); }
    public static IntPtr[] Children(IntPtr h) { var a=new List<IntPtr>(); EnumChildWindows(h,(c,p)=>{a.Add(c);return true;},IntPtr.Zero); return a.ToArray(); }
    public static IntPtr Target(IntPtr frame, int x, int y) {
        var client=ClientBounds(frame);
        if(Class(frame)=="CabinetWClass" && y<client.Top+136) {
            var input=Children(frame).FirstOrDefault(c=>Class(c)=="InputSiteWindowClass" || Class(c)=="Windows.UI.Input.InputSite.WindowClass");
            if(input!=IntPtr.Zero)return input;
        }
        IntPtr result=frame; int area=int.MaxValue;
        foreach(var c in Children(frame)) { if(!IsWindowVisible(c))continue; var r=Bounds(c);
            if(r.Contains(x,y) && r.Width*r.Height<area) { result=c; area=r.Width*r.Height; }
        } return result;
    }
    public static IntPtr List(IntPtr h) { return Children(h).LastOrDefault(c=>Class(c)=="DirectUIHWND" && IsWindowVisible(c) && Bounds(c).Width>300 && Bounds(c).Top>=120); }
    public static IntPtr[] Popups(IntPtr frame) {
        var a=new List<IntPtr>(); int owner=Owner(frame);
        EnumWindows((h,p)=>{if(h!=frame && IsWindowVisible(h) && Owner(h)==owner && Bounds(h).Width>20 && Bounds(h).Height>10 && GetAncestor(h,3)==frame)a.Add(h);return true;},IntPtr.Zero);
        return a.ToArray();
    }
    public static void Activate(IntPtr h) {
        RequireHiddenWindow(h);
        int pid;uint remote=GetWindowThreadProcessId(h,out pid),local=GetCurrentThreadId();bool attached=AttachThreadInput(local,remote,true);
        try{SetActiveWindow(h);SetFocus(h);}finally{if(attached)AttachThreadInput(local,remote,false);}
    }
    public static void FocusControl(IntPtr h) {
        RequireHiddenWindow(h);
        int pid;uint remote=GetWindowThreadProcessId(h,out pid),local=GetCurrentThreadId();bool attached=AttachThreadInput(local,remote,true);
        try{SetFocus(h);}finally{if(attached)AttachThreadInput(local,remote,false);}
    }
    public static void EditText(IntPtr h,string text) {
        RequireHiddenWindow(h);
        if(Class(h)!="Edit")throw new Exception("The focused hidden control must be an Edit window");
        SendMessageText(h,12,IntPtr.Zero,text);
    }
    public static string EditValue(IntPtr h) {
        RequireHiddenWindow(h);
        if(Class(h)!="Edit")throw new Exception("The focused hidden control must be an Edit window");
        int size=SendMessage(h,14,IntPtr.Zero,IntPtr.Zero).ToInt32();
        if(size<0 || size>65536)throw new Exception("Unexpected edit text length");
        var text=new StringBuilder(size+1);
        SendMessageBuffer(h,13,(IntPtr)text.Capacity,text);
        return text.ToString();
    }
    public static void Key(IntPtr h, int key, params int[] modifiers) {
        RequireHiddenWindow(h);inputFrame=h;
        int pid; uint remote=GetWindowThreadProcessId(h,out pid), local=GetCurrentThreadId();
        if(keyboardAttached && keyboardThread!=remote)ResetKeys(inputFrame);
        if(!keyboardAttached){keyboardAttached=AttachThreadInput(local,remote,true);keyboardThread=remote;}
        if(!keyboardAttached)throw new Exception("Cannot attach the hidden test input queue");
        { var state=new byte[256]; foreach(var k in modifiers)state[k]=128; SetKeyboardState(state);
            var target=Focus(h);if(target==IntPtr.Zero){SetFocus(h);target=h;}
            PostMessage(target,256,(IntPtr)key,(IntPtr)1); PostMessage(target,257,(IntPtr)key,(IntPtr)(-1073741823));
            // Detaching resets keyboard state. Keep this hidden input queue attached
            // until ResetKeys, after the application has dispatched both messages.
        }
    }
    public static void ResetKeys(IntPtr h) { RequireHiddenWindow(h);if(!keyboardAttached)return;SetKeyboardState(new byte[256]);AttachThreadInput(GetCurrentThreadId(),keyboardThread,false);keyboardAttached=false; }
    public static void Type(string text) {
        RequireHiddenWindow(inputFrame);var target=Focus(inputFrame);if(target==IntPtr.Zero)throw new Exception("No focused test control");
        foreach(char ch in text) {
            PostMessage(target,258,(IntPtr)ch,(IntPtr)1);
        }
    }
    public static void Point(IntPtr h, int x, int y, string action="hover") {
        RequireHiddenWindow(h);inputFrame=h;
        if(action!="leave")h=Target(h,x,y);
        if(pointerWindow!=IntPtr.Zero && pointerWindow!=h && IsWindow(pointerWindow))PostMessage(pointerWindow,675,IntPtr.Zero,IntPtr.Zero);
        pointerWindow=h;
        var p=ClientBounds(h); int xy=((y-p.Top)<<16) | ((x-p.Left)&65535);
        PostMessage(h,512,IntPtr.Zero,(IntPtr)xy);
        if(action=="leave"){PostMessage(h,675,IntPtr.Zero,IntPtr.Zero);return;}
        uint down=action=="right"?516u:513u, up=action=="right"?517u:514u;
        if(action=="click" || action=="right" || action=="press")PostMessage(h,down,(IntPtr)(action=="right"?2:1),(IntPtr)xy);
        if(action=="click" || action=="right" || action=="release")PostMessage(h,up,IntPtr.Zero,(IntPtr)xy);
    }
    public static void Wheel(IntPtr h, int x, int y, int delta) { RequireHiddenWindow(h);PostMessage(h,522,(IntPtr)(delta<<16),(IntPtr)((y<<16)|(x&65535))); }
    public static void Capture(IntPtr h, string file, bool popups=true) {
        RequireHiddenWindow(h);
        var r=Bounds(h); if(r.Width<1 || r.Height<1)throw new Exception("Empty window");
        using(var b=new Bitmap(r.Width,r.Height,PixelFormat.Format32bppArgb))using(var g=Graphics.FromImage(b)) {
            var dc=g.GetHdc(); bool ok; try{ok=PrintWindow(h,dc,2);}finally{g.ReleaseHdc(dc);} if(!ok)throw new Exception("PrintWindow failed");
            if(popups)foreach(var p in Popups(h).Reverse()) {
                var pr=Bounds(p); if(pr.Width>r.Width*2 || pr.Height>r.Height*2)continue;
                using(var pb=new Bitmap(pr.Width,pr.Height))using(var pg=Graphics.FromImage(pb)) {
                    dc=pg.GetHdc(); try{PrintWindow(p,dc,2);}finally{pg.ReleaseHdc(dc);}
                    g.DrawImageUnscaled(pb,pr.Left-r.Left,pr.Top-r.Top);
                }
            }
            b.Save(file,ImageFormat.Png);
        }
    }
}
