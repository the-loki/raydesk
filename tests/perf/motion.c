// Full-screen, repeatable motion. Matched input toggles a high-contrast patch.
#include <X11/Xlib.h>
#include <X11/XKBlib.h>
#include <X11/keysym.h>
#include <stdint.h>
#include <stdlib.h>
#include <time.h>
#include <unistd.h>
#include <poll.h>
#include <stdio.h>
#include <string.h>

static int64_t ns(void){
    struct timespec t;
    clock_gettime(CLOCK_MONOTONIC,&t);
    return t.tv_sec*1000000000LL+t.tv_nsec;
}

int main(int argc, char **argv){
    const int hz=getenv("SOURCE_HZ") ? atoi(getenv("SOURCE_HZ")) : 120;
    if (hz!=60 && hz!=120 && hz!=240) return 1;
    const int passes = getenv("SLOW_SOURCE") ? 32 : 1;
    int still=getenv("STILL_DESKTOP") != NULL;
    const int panels=getenv("PANELS") != NULL;
    const int pointer=getenv("POINTER_MARKER") != NULL;
    const char *log_path=getenv("KEY_LOG");
    FILE *events=log_path ? fopen(log_path,"w") : NULL;
    if(log_path && !events) return 4;
    const char *motion_path=getenv("MOTION_LOG");
    FILE *updates=motion_path ? fopen(motion_path,"w") : NULL;
    if(motion_path && !updates) return 4;
    Display *d=XOpenDisplay(NULL);
    if(!d) return 2;
    int screen=DefaultScreen(d);
    int w=DisplayWidth(d,screen),h=DisplayHeight(d,screen);
    Window window=XCreateSimpleWindow(d,DefaultRootWindow(d),0,0,w,h,0,0,0);
    Bool supported=False;
    if (!XkbSetDetectableAutoRepeat(d,True,&supported) || !supported) return 3;
    XSelectInput(d,window,KeyPressMask|KeyReleaseMask|(pointer ? PointerMotionMask : 0));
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
    for(int i=0;i<2200LL*w*h/(1920*1080);i++){
        XSetForeground(d,gc,0x505050+(unsigned)rand()%0x999999);
        int r=rand()%30+4;
        XFillArc(d,background,gc,rand()%w,rand()%h,r,r,0,360*64);
    }
    int cols=w/310;
    for(int i=0;i<cols*(h/345);i++){
        int x=28+i%cols*310,y=32+i/cols*345;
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
    if(argc==2 && strcmp(argv[1],"--background")==0) {
        XImage *image=XGetImage(d,background,0,0,w,h,AllPlanes,ZPixmap);
        if(!image || image->bits_per_pixel!=32 || image->bytes_per_line!=w*4) return 5;
        return fwrite(image->data,(size_t)w*4,h,stdout)==(size_t)h ? 0 : 6;
    }
    const unsigned int key=XKeysymToKeycode(d,XK_x);
    const unsigned int freeze=XKeysymToKeycode(d,XK_s);
    struct pollfd input={ConnectionNumber(d),POLLIN,0};
    int64_t zero=ns(),next=zero;
    unsigned response=0;
    int pressed=0;
    for(;;){
        int dirty=0;
        while(XPending(d)){
            XEvent e;
            XNextEvent(d,&e);
            if(e.type==KeyPress && e.xkey.keycode==freeze){
                still=1;
                next=0;
            }
            if(e.type==KeyRelease && e.xkey.keycode==key) pressed=0;
            int match=e.type==KeyPress && e.xkey.keycode==key && !pressed;
            if(pointer){
                // Require the next position. Ignore duplicates and stale or incidental motion.
                int goal=(response+1)&255;
                match=e.type==MotionNotify &&
                    abs(e.xmotion.x-(256+((goal*73)&255)*5))<=2 &&
                    abs(e.xmotion.y-(420+200*(goal%2)))<=2;
            }
            if(match){
                if(events){
                    fprintf(events,"%.9f\n",ns()/1e9);
                    fflush(events);
                }
                pressed=!pointer;
                response=(response+1)&255;
                if(still) next=0;
                dirty=1;
            }
        }
        int64_t t=ns();
        const int animated=t>=next;
        if(animated){
            unsigned long tick=still ? response*137UL : (unsigned long)((t-zero)*hz/1000000000);
            next=zero+(tick+1)*1000000000/hz;
            if(still) next=zero+3600LL*1000000000;
            for(int i=0;i<passes;i++) {
                unsigned long pos=tick*(480/hz);
                XCopyArea(d,background,frame,gc,pos%w,0,w,panels?160:h,0,0);
                if(panels) {
                    for(int j=0,y=160;y<h;j++,y+=96) {
                        int x=(pos*(j%6+1))%w;
                        if(j%2) x=w-x;
                        XCopyArea(d,background,frame,gc,x,y,w,h-y<96?h-y:96,0,y);
                    }
                }
            }
            // A gray code makes distinct frames observable after lossy compression.
            tick&=4095;
            for(int i=0;i<12;i++){
                XSetForeground(d,gc,((tick^(tick>>1))>>i)&1?0xffffff:0);
                XFillRectangle(d,frame,gc,192+i*48,0,48,112);
            }
            dirty=1;
        }
        if(dirty){
            XSetForeground(d,gc,(response&1)?0x00ee20:0xee0011);
            XFillRectangle(d,frame,gc,0,0,192,144);
            // An eight-bit press number disambiguates changes after delayed input.
            for(int i=0;i<8;i++){
                XSetForeground(d,gc,(response>>i)&1?0xffffff:0);
                XFillRectangle(d,frame,gc,64+i*16,0,16,144);
            }
            XCopyArea(d,frame,window,gc,0,0,w,h,0,0);
            // Bound the test app to one repaint in flight. Otherwise an
            // overloaded X server can queue hundreds of stale animation ticks.
            XSync(d,False);
            if(updates && animated){
                fprintf(updates,"%.9f\n",ns()/1e9);
                fflush(updates);
            }
        }
        int ms=(int)((next-ns()+999999)/1000000);
        if(ms>0 && !XPending(d)) poll(&input,1,ms);
    }
}
