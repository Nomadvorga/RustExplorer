using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Threading;

public sealed class ScrollMeasurement {
    [StructLayout(LayoutKind.Sequential)] struct Message { public IntPtr Hwnd;public uint Id;public IntPtr W,L;public uint Time;public int X,Y;public uint Private; }
    delegate void EventCallback(IntPtr hook,uint kind,IntPtr window,int objectId,int child,uint thread,uint time);
    [DllImport("user32")] static extern IntPtr SetWinEventHook(uint first,uint last,IntPtr module,EventCallback callback,uint process,uint thread,uint flags);
    [DllImport("user32")] static extern bool UnhookWinEvent(IntPtr hook);
    [DllImport("user32")] static extern bool PeekMessage(out Message message,IntPtr window,uint first,uint last,uint remove);
    [DllImport("user32")] static extern bool TranslateMessage(ref Message message);
    [DllImport("user32")] static extern IntPtr DispatchMessage(ref Message message);
    [DllImport("user32")] static extern uint GetGuiResources(IntPtr process,uint flags);
    public sealed class Sample { public double Milliseconds,CpuMilliseconds,PrivateMiB,WorkingMiB;public int Handles;public uint Gdi,User; }
    readonly List<Sample> samples=new List<Sample>();
    readonly Thread worker;
    public int WheelMessages,ReorderEvents,SelectionEvents,FocusEvents;
    public double ElapsedMilliseconds,CpuMilliseconds;
    public string Error;
    public bool Done {get {return !worker.IsAlive;}}
    public Sample[] Samples {get {return samples.ToArray();}}
    public ScrollMeasurement(IntPtr frame,IntPtr list,int milliseconds,int hz,bool scroll) {
        if(!UiNative.Desktop().StartsWith("RustParity",StringComparison.Ordinal))throw new Exception("Hidden desktop required");
        int pid=UiNative.Owner(frame);var rect=UiNative.Bounds(list);
        worker=new Thread(()=>{
            EventCallback callback=(eventHook,kind,window,obj,child,thread,time)=>{if(kind==0x8004)ReorderEvents++;else if(kind>=0x8006&&kind<=0x8009)SelectionEvents++;else if(kind==0x8005)FocusEvents++;};
            IntPtr hook=IntPtr.Zero;
            try {using(var process=Process.GetProcessById(pid)) {
                hook=SetWinEventHook(0x8004,0x8009,IntPtr.Zero,callback,(uint)pid,0,0);
                var clock=new Stopwatch();process.Refresh();double start=process.TotalProcessorTime.TotalMilliseconds;clock.Start();double nextWheel=0,nextSample=0;
                while(clock.Elapsed.TotalMilliseconds<milliseconds) {
                    double now=clock.Elapsed.TotalMilliseconds;
                    if(scroll&&now>=nextWheel) {int delta=((int)(now/4000)%2==0)?-120:120;UiNative.Wheel(list,rect.Left+rect.Width/2,rect.Top+rect.Height/2,delta);WheelMessages++;nextWheel+=1000.0/hz;}
                    Message message;while(PeekMessage(out message,IntPtr.Zero,0,0,1)){TranslateMessage(ref message);DispatchMessage(ref message);}
                    if(now>=nextSample) {process.Refresh();samples.Add(new Sample {Milliseconds=now,CpuMilliseconds=process.TotalProcessorTime.TotalMilliseconds-start,PrivateMiB=process.PrivateMemorySize64/1048576.0,WorkingMiB=process.WorkingSet64/1048576.0,Handles=process.HandleCount,Gdi=GetGuiResources(process.Handle,0),User=GetGuiResources(process.Handle,1)});nextSample+=250;}
                    Thread.Sleep(1);
                }
                process.Refresh();CpuMilliseconds=process.TotalProcessorTime.TotalMilliseconds-start;ElapsedMilliseconds=clock.Elapsed.TotalMilliseconds;
            }}catch(Exception e){Error=e.ToString();}finally{if(hook!=IntPtr.Zero)UnhookWinEvent(hook);GC.KeepAlive(callback);}
        });worker.IsBackground=true;worker.Start();
    }
}
