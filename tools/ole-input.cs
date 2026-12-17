using System;
using System.Collections.Generic;
using System.Drawing;
using System.Drawing.Imaging;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;

// Genuine input for the explicitly authorized visible-desktop OLE test only.
// Callers must identify their owned windows before using this helper.
public static class OleInput {
    public delegate bool Callback(IntPtr window, IntPtr parameter);
    [StructLayout(LayoutKind.Sequential)] public struct Rect { public int Left, Top, Right, Bottom; }
    [StructLayout(LayoutKind.Sequential)] struct Mouse { public int X,Y; public uint Data,Flags,Time; public UIntPtr Extra; }
    [StructLayout(LayoutKind.Sequential)] struct Keyboard { public ushort Key,Scan; public uint Flags,Time; public UIntPtr Extra; }
    [StructLayout(LayoutKind.Explicit)] struct Payload { [FieldOffset(0)] public Mouse Mouse; [FieldOffset(0)] public Keyboard Keyboard; }
    [StructLayout(LayoutKind.Sequential)] struct Input { public uint Type; public Payload Payload; }
    [DllImport("user32",SetLastError=true)] static extern uint SendInput(uint count,Input[] input,int size);
    [DllImport("user32")] public static extern int GetSystemMetrics(int index);
    [DllImport("user32")] public static extern bool GetCursorPos(out Point point);
    [DllImport("user32")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32")] public static extern bool SetForegroundWindow(IntPtr window);
    [DllImport("user32")] public static extern bool IsWindow(IntPtr window);
    [DllImport("user32")] public static extern bool IsWindowVisible(IntPtr window);
    [DllImport("user32")] public static extern bool EnumWindows(Callback callback,IntPtr parameter);
    [DllImport("user32")] public static extern bool EnumChildWindows(IntPtr window,Callback callback,IntPtr parameter);
    [DllImport("user32")] public static extern uint GetWindowThreadProcessId(IntPtr window,out int process);
    [DllImport("user32",CharSet=CharSet.Unicode)] static extern int GetClassName(IntPtr window,StringBuilder buffer,int size);
    [DllImport("user32",CharSet=CharSet.Unicode)] static extern int GetWindowText(IntPtr window,StringBuilder buffer,int size);
    [DllImport("user32")] static extern bool GetWindowRect(IntPtr window,out Rect rect);
    [DllImport("user32")] public static extern bool MoveWindow(IntPtr window,int x,int y,int width,int height,bool repaint);
    [DllImport("user32")] public static extern bool ShowWindow(IntPtr window,int command);
    [DllImport("user32")] static extern bool SetWindowPos(IntPtr window,IntPtr after,int x,int y,int width,int height,uint flags);
    [DllImport("user32")] public static extern bool PostMessage(IntPtr window,uint message,IntPtr w,IntPtr l);
    [DllImport("user32")] static extern IntPtr WindowFromPoint(Point point);
    [DllImport("user32")] static extern IntPtr GetAncestor(IntPtr window,uint flags);
    [DllImport("user32")] static extern short GetAsyncKeyState(int key);
    [DllImport("user32")] static extern bool PrintWindow(IntPtr window,IntPtr dc,uint flags);
    [DllImport("user32")] static extern IntPtr SendMessage(IntPtr window,uint message,IntPtr w,IntPtr l);
    [DllImport("user32")] static extern int GetMenuItemCount(IntPtr menu);
    [DllImport("user32")] static extern uint GetMenuItemID(IntPtr menu,int position);
    [DllImport("user32")] static extern uint GetMenuState(IntPtr menu,uint position,uint flags);
    [DllImport("user32",CharSet=CharSet.Unicode)] static extern int GetMenuString(IntPtr menu,uint position,StringBuilder text,int length,uint flags);
    [DllImport("user32")] static extern bool GetMenuItemRect(IntPtr window,IntPtr menu,uint position,out Rect rect);
    [DllImport("kernel32")] static extern uint GetCurrentThreadId();
    [DllImport("user32")] static extern IntPtr GetThreadDesktop(uint thread);
    [DllImport("user32",CharSet=CharSet.Unicode)] static extern bool GetUserObjectInformation(IntPtr handle,int index,StringBuilder buffer,int size,out int needed);
    public static string Desktop() { var text=new StringBuilder(256);int needed;GetUserObjectInformation(GetThreadDesktop(GetCurrentThreadId()),2,text,512,out needed);return text.ToString(); }
    public static string Class(IntPtr window) { var text=new StringBuilder(256);GetClassName(window,text,text.Capacity);return text.ToString(); }
    public static string Title(IntPtr window) { var text=new StringBuilder(2048);GetWindowText(window,text,text.Capacity);return text.ToString(); }
    public static int Process(IntPtr window) { int process;GetWindowThreadProcessId(window,out process);return process; }
    public static Rectangle Bounds(IntPtr window) { Rect rect;GetWindowRect(window,out rect);return Rectangle.FromLTRB(rect.Left,rect.Top,rect.Right,rect.Bottom); }
    public static IntPtr RootAt(int x,int y) { return GetAncestor(WindowFromPoint(new Point(x,y)),2); }
    public static IntPtr Frame(int process) {
        IntPtr found=IntPtr.Zero;
        EnumWindows((window,p)=>{if(Process(window)==process && Class(window)=="RustExplorerFrame"){found=window;return false;}return true;},IntPtr.Zero);
        return found;
    }
    public static IntPtr List(IntPtr owner) {
        IntPtr found=IntPtr.Zero;int area=0;
        EnumChildWindows(owner,(window,p)=>{var rect=Bounds(window);if(IsWindowVisible(window)&&Class(window)=="DirectUIHWND"&&rect.Width>300&&rect.Height>100&&rect.Width*rect.Height>area){found=window;area=rect.Width*rect.Height;}return true;},IntPtr.Zero);
        return found;
    }
    static void Send(Input input) { if(SendInput(1,new[]{input},Marshal.SizeOf(typeof(Input)))!=1)throw new InvalidOperationException("SendInput failed with Windows error "+Marshal.GetLastWin32Error()); }
    static void MouseEvent(uint flags,int x=0,int y=0) { Send(new Input{Type=0,Payload=new Payload{Mouse=new Mouse{X=x,Y=y,Flags=flags}}}); }
    public static void Move(int x,int y) {
        int left=GetSystemMetrics(76),top=GetSystemMetrics(77),width=GetSystemMetrics(78),height=GetSystemMetrics(79);
        MouseEvent(0x8001|0x4000,(int)Math.Round((x-left)*65535.0/Math.Max(1,width-1)),(int)Math.Round((y-top)*65535.0/Math.Max(1,height-1)));
    }
    public static void Key(int key,bool down) { Send(new Input{Type=1,Payload=new Payload{Keyboard=new Keyboard{Key=(ushort)key,Flags=down?0u:2u}}}); }
    public static void Tap(int key) {
        Key(key,true);
        try { Thread.Sleep(80); }
        finally { Key(key,false); }
    }
    public static void RequireIdle() {
        foreach(int key in new[]{1,2,4,16,17,18,91,92})if((GetAsyncKeyState(key)&0x8000)!=0)throw new InvalidOperationException("A mouse button or modifier is held; the owned-window input test cannot start.");
    }
    public static void Activate(IntPtr owner) {
        if(!IsWindow(owner)||!IsWindowVisible(owner))throw new InvalidOperationException("Owned window is unavailable");
        SetForegroundWindow(owner);Thread.Sleep(120);
    }
    public static void Place(IntPtr owner,int x,int y,int width,int height) {
        if(!IsWindow(owner))throw new InvalidOperationException("Owned window is unavailable");
        ShowWindow(owner,9);
        // Keep only our temporary test windows above existing topmost windows.
        // The caller closes every owned window in its finally block.
        if(!SetWindowPos(owner,new IntPtr(-1),x,y,width,height,0x10|0x40))throw new InvalidOperationException("Cannot place the owned test window");
        Thread.Sleep(150);
    }
    public static void Drag(IntPtr source,IntPtr target,int sx,int sy,int tx,int ty,int modifier,bool cancel) {
        Drag(source,target,sx,sy,tx,ty,modifier,cancel,false);
    }
    public static void Drag(IntPtr source,IntPtr target,int sx,int sy,int tx,int ty,int modifier,bool cancel,bool right) {
        RequireIdle();Activate(source);
        if(RootAt(sx,sy)!=source||RootAt(tx,ty)!=target)throw new InvalidOperationException("Drag endpoints must be inside the two identified owned windows: source="+source+" at "+sx+","+sy+" actual="+RootAt(sx,sy)+" "+Class(RootAt(sx,sy))+" bounds="+Bounds(source)+"; target="+target+" at "+tx+","+ty+" actual="+RootAt(tx,ty)+" "+Class(RootAt(tx,ty))+" bounds="+Bounds(target));
        Move(sx,sy);Thread.Sleep(70);
        bool held=false;
        try {
            if(modifier!=0)Key(modifier,true);
            MouseEvent(right?8u:2u);held=true;Thread.Sleep(100);
            for(int step=1;step<=24;step++){Move(sx+(tx-sx)*step/24,sy+(ty-sy)*step/24);Thread.Sleep(20);}
            Thread.Sleep(200);
            if(RootAt(tx,ty)!=target){Tap(27);throw new InvalidOperationException("Another window covered the owned drop destination");}
            if(cancel){Tap(27);Thread.Sleep(80);}
            MouseEvent(right?16u:4u);held=false;Thread.Sleep(160);
        } finally {
            if(held){Tap(27);MouseEvent(right?16u:4u);}
            if(modifier!=0)Key(modifier,false);
        }
    }
    public sealed class MenuEntry {
        public int Position; public uint Id; public string Text; public bool Enabled,Separator;
    }
    public static IntPtr NativePopup(int firstProcess,int secondProcess) {
        IntPtr found=IntPtr.Zero;
        EnumWindows((window,p)=>{
            int process=Process(window);
            if((process==firstProcess||process==secondProcess)&&IsWindowVisible(window)&&Class(window)=="#32768") { found=window;return false; }
            return true;
        },IntPtr.Zero);
        return found;
    }
    public static MenuEntry[] MenuEntries(IntPtr popup) {
        if(!IsWindow(popup)||Class(popup)!="#32768")throw new InvalidOperationException("A native popup is required");
        var menu=SendMessage(popup,0x1e1,IntPtr.Zero,IntPtr.Zero);
        var entries=new List<MenuEntry>();
        for(int index=0;index<GetMenuItemCount(menu);index++){
            var text=new StringBuilder(1024);GetMenuString(menu,(uint)index,text,text.Capacity,0x400);
            uint state=GetMenuState(menu,(uint)index,0x400);
            entries.Add(new MenuEntry{Position=index,Id=GetMenuItemID(menu,index),Text=text.ToString(),Enabled=(state&3)==0,Separator=(state&0x800)!=0});
        }
        return entries.ToArray();
    }
    public static void ChooseMenu(IntPtr popup,int firstProcess,int secondProcess,int position) {
        RequireIdle();
        int process=Process(popup);
        if(!IsWindow(popup)||!IsWindowVisible(popup)||Class(popup)!="#32768"||(process!=firstProcess&&process!=secondProcess))throw new InvalidOperationException("The popup must belong to an identified owned process");
        var entries=MenuEntries(popup);
        if(position<0||position>=entries.Length||!entries[position].Enabled||entries[position].Separator)throw new InvalidOperationException("The observed menu choice is unavailable");
        var menu=SendMessage(popup,0x1e1,IntPtr.Zero,IntPtr.Zero);Rect rect;
        if(!GetMenuItemRect(IntPtr.Zero,menu,(uint)position,out rect))throw new InvalidOperationException("Cannot locate the actual native menu item");
        int x=(rect.Left+rect.Right)/2,y=(rect.Top+rect.Bottom)/2;
        if(RootAt(x,y)!=popup)throw new InvalidOperationException("Another window covered the owned native menu");
        Move(x,y);Thread.Sleep(80);MouseEvent(2);
        try { Thread.Sleep(80); } finally { MouseEvent(4); }
    }
    public static void Capture(IntPtr owner,string path) {
        var rect=Bounds(owner);
        using(var image=new Bitmap(rect.Width,rect.Height,PixelFormat.Format32bppArgb))using(var graphics=Graphics.FromImage(image)){
            var dc=graphics.GetHdc();bool ok;try{ok=PrintWindow(owner,dc,2);}finally{graphics.ReleaseHdc(dc);}if(!ok)throw new InvalidOperationException("PrintWindow failed for the owned test window");image.Save(path,ImageFormat.Png);
        }
    }
}
