// Full-screen, repeatable 120 Hz motion. X toggles a high-contrast response patch.
#include <X11/Xlib.h>
#include <X11/keysym.h>
#include <stdint.h>
#include <stdlib.h>
#include <time.h>
#include <unistd.h>
#include <poll.h>

static int64_t ns(void){
    struct timespec t;
    clock_gettime(CLOCK_MONOTONIC,&t);
    return t.tv_sec*1000000000LL+t.tv_nsec;
}

int main(void){
    Display *d=XOpenDisplay(NULL);
    if(!d) return 2;
    int screen=DefaultScreen(d);
    int w=DisplayWidth(d,screen),h=DisplayHeight(d,screen);
    Window window=XCreateSimpleWindow(d,DefaultRootWindow(d),0,0,w,h,0,0,0);
    XSelectInput(d,window,KeyPressMask);
    XMapRaised(d,window);
    XSetInputFocus(d,window,RevertToParent,CurrentTime);
    GC gc=XCreateGC(d,window,0,NULL);
    Pixmap background=XCreatePixmap(d,window,2*w,h,DefaultDepth(d,screen));
    Pixmap frame=XCreatePixmap(d,window,w,h,DefaultDepth(d,screen));
    for(int y=0;y<h;y++){
        XSetForeground(d,gc,0x14255a+(unsigned)y*0x07080a/h);
        XDrawLine(d,background,gc,0,y,w-1,y);
    }
    // A scrolling wallpaper with opaque windows, lines, icons and small text.
    srand(313);
    for(int i=0;i<2200;i++){
        XSetForeground(d,gc,0x505050+(unsigned)rand()%0x999999);
        int r=rand()%30+4;
        XFillArc(d,background,gc,rand()%w,rand()%h,r,r,0,360*64);
    }
    for(int i=0;i<18;i++){
        int x=28+i%6*310,y=32+i/6*345;
        XSetForeground(d,gc,0xe1ebff);
        XFillRectangle(d,background,gc,x,y,278,301);
        XSetForeground(d,gc,0x32489a);
        XFillRectangle(d,background,gc,x,y,278,32);
        XSetForeground(d,gc,0xffffff);
        XDrawString(d,background,gc,x+12,y+21,"Raydesk   /   Workspace",23);
        for(int j=0;j<10;j++){
            XSetForeground(d,gc,rand()%0x667788);
            XFillRectangle(d,background,gc,x+14,y+46+j*24,14,14);
            XDrawString(d,background,gc,x+38,y+57+j*24,"Input, capture, encode, present",30);
        }
    }
    XCopyArea(d,background,background,gc,0,0,w,h,w,0);
    const unsigned int key=XKeysymToKeycode(d,XK_x);
    struct pollfd input={ConnectionNumber(d),POLLIN,0};
    int64_t zero=ns(),next=zero;
    int response=0;
    for(;;){
        int dirty=0;
        while(XPending(d)){
            XEvent e;
            XNextEvent(d,&e);
            if(e.type==KeyPress && e.xkey.keycode==key){
                response^=1;
                dirty=1;
            }
        }
        int64_t t=ns();
        if(t>=next){
            unsigned long tick=(t-zero)*120/1000000000;
            next=zero+(tick+1)*1000000000/120;
            XCopyArea(d,background,frame,gc,(tick*4)%w,0,w,h,0,0);
            // A gray code makes distinct frames observable after lossy compression.
            for(int i=0;i<12;i++){
                XSetForeground(d,gc,((tick^(tick>>1))>>i)&1?0xffffff:0);
                XFillRectangle(d,frame,gc,192+i*48,0,48,112);
            }
            dirty=1;
        }
        if(dirty){
            XSetForeground(d,gc,response?0x00ee20:0xee0011);
            XFillRectangle(d,frame,gc,0,0,192,144);
            XCopyArea(d,frame,window,gc,0,0,w,h,0,0);
            XFlush(d);
        }
        int ms=(int)((next-ns()+999999)/1000000);
        if(ms>0) poll(&input,1,ms);
    }
}
