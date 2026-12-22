#import <AVFoundation/AVFoundation.h>
#import <AppKit/AppKit.h>
#import <AudioToolbox/AudioToolbox.h>
#import <CommonCrypto/CommonDigest.h>
#import <CoreAudio/CoreAudio.h>
#import <QuartzCore/QuartzCore.h>
#import <ApplicationServices/ApplicationServices.h>
#import <ScreenCaptureKit/ScreenCaptureKit.h>
#import <VideoToolbox/VideoToolbox.h>
#import <Vision/Vision.h>
#import <libproc.h>
#import <os/lock.h>
#import <signal.h>
#import <stdatomic.h>
#import <errno.h>
#import <unistd.h>
#import "system-plane.h"

static void onMain(void (^action)(void)){
    if(NSThread.isMainThread) action(); else dispatch_sync(dispatch_get_main_queue(), action);
}
static __weak NSWindow *hoverWidget;
static _Atomic NSInteger overlayWindowNumber = 0;
static _Atomic bool overlayProtectCapture = false;
static _Atomic pid_t lastExternalApp = 0;

static BOOL protectCaptureEnv(void) {
    const char *raw = getenv("HOVER_PROTECT_CAPTURE");
    if (!raw) return NO;
    NSString *s = [[NSString stringWithUTF8String:raw]
        stringByTrimmingCharactersInSet:NSCharacterSet.whitespaceAndNewlineCharacterSet]
        .lowercaseString;
    if (!s.length) return NO;
    return !([s isEqualToString:@"0"] || [s isEqualToString:@"false"] ||
             [s isEqualToString:@"no"] || [s isEqualToString:@"off"]);
}

static NSWindowSharingType overlaySharingType(void) {
    return (atomic_load(&overlayProtectCapture) || protectCaptureEnv())
        ? NSWindowSharingNone
        : NSWindowSharingReadOnly;
}
void rd_track_widget(void *handle) {
    NSWindow *window = (__bridge NSWindow *)handle;
    onMain(^{
        hoverWidget = window;
        static dispatch_once_t once;
        dispatch_once(&once, ^{
            NSWorkspace *workspace = NSWorkspace.sharedWorkspace;
            pid_t active = workspace.frontmostApplication.processIdentifier;
            if (active > 0 && active != getpid()) atomic_store(&lastExternalApp, active);
            [workspace.notificationCenter addObserverForName:NSWorkspaceDidActivateApplicationNotification
                                                     object:nil queue:NSOperationQueue.mainQueue
                                                 usingBlock:^(NSNotification *note) {
                NSRunningApplication *app = note.userInfo[NSWorkspaceApplicationKey];
                if (app.processIdentifier > 0 && app.processIdentifier != getpid())
                    atomic_store(&lastExternalApp, app.processIdentifier);
            }];
        });
    });
}
void rd_track_overlay(void *handle, bool protectCapture) {
    NSWindow *window = (__bridge NSWindow *)handle;
    atomic_store(&overlayProtectCapture, protectCapture);
    onMain(^{
        atomic_store(&overlayWindowNumber, window ? window.windowNumber : 0);
        if (window) {
            window.level = NSFloatingWindowLevel;
            window.ignoresMouseEvents = YES;
            window.sharingType = overlaySharingType();
        }
    });
}
static CGDirectDisplayID screenID(NSScreen *screen);
static CGDirectDisplayID displayForRect(CGRect window);
static NSDictionary *top(void);
void rd_overlay_display(void *handle, uint32_t targetDisplay) {
    NSWindow *window = (__bridge NSWindow *)handle;
    if (!window) return;
    onMain(^{
        NSScreen *screen = nil;
        if (targetDisplay) {
            for (NSScreen *candidate in NSScreen.screens) {
                if (screenID(candidate) == targetDisplay) {
                    screen = candidate;
                    break;
                }
            }
        }
        if (!screen) {
            NSDictionary *front = top();
            if (front) {
                NSDictionary *b = front[@"bounds"];
                CGRect r = CGRectMake([b[@"x"] doubleValue], [b[@"y"] doubleValue],
                                      [b[@"w"] doubleValue], [b[@"h"] doubleValue]);
                CGDirectDisplayID activeDisplay = displayForRect(r);
                if (activeDisplay) {
                    for (NSScreen *candidate in NSScreen.screens) {
                        if (screenID(candidate) == activeDisplay) {
                            screen = candidate;
                            break;
                        }
                    }
                }
            }
        }
        if (!screen) screen = hoverWidget.screen;
        if (!screen) {
            NSPoint mouse = NSEvent.mouseLocation;
            for (NSScreen *candidate in NSScreen.screens) {
                if (NSPointInRect(mouse, candidate.frame)) {
                    screen = candidate;
                    break;
                }
            }
        }
        if (!screen) screen = NSScreen.mainScreen ?: NSScreen.screens.firstObject;
        if (!screen) return;
        NSRect frame = screen.visibleFrame;
        window.opaque = NO;
        window.backgroundColor = NSColor.clearColor;
        window.hasShadow = NO;
        window.ignoresMouseEvents = YES;
        window.hidesOnDeactivate = NO;
        window.level = NSFloatingWindowLevel;
        window.sharingType = overlaySharingType();
        window.collectionBehavior = NSWindowCollectionBehaviorCanJoinAllSpaces |
            NSWindowCollectionBehaviorFullScreenAuxiliary | NSWindowCollectionBehaviorIgnoresCycle;
        if (!NSEqualRects(window.frame, frame)) {
            [window setFrame:frame display:NO animate:NO];
        }
        atomic_store(&overlayWindowNumber, window.windowNumber);
        [window orderFrontRegardless];
    });
}
bool rd_widget_active(void *handle) {
    NSWindow *window = (__bridge NSWindow *)handle;
    __block bool active = false;
    onMain(^{ active = NSApp.active && window.keyWindow; });
    return active;
}

void rd_dock_control(const unsigned char *data,size_t size,bool visible) {
    // This data lives in the binary. Cache both images for the app's lifetime.
    onMain(^{
        static NSImage *idle, *active;
        if (!idle) {
            idle = NSApp.applicationIconImage;
            active = [[NSImage alloc] initWithData:[NSData dataWithBytes:data length:size]];
        }
        NSImage *next = visible ? active : idle;
        if (next && NSApp.applicationIconImage != next) NSApp.applicationIconImage = next;
    });
}
void rd_move_widget(void *handle, double dx, double dy, double *position){
    NSWindow *window=(__bridge NSWindow *)handle;
    onMain(^{
        NSPoint pointer=NSEvent.mouseLocation;
        NSScreen *screen=window.screen ?: NSScreen.mainScreen;
        for (NSScreen *candidate in NSScreen.screens) {
            if (NSPointInRect(pointer, candidate.frame)) {
                screen = candidate;
                break;
            }
        }
        NSRect area=screen.visibleFrame, frame=window.frame;
        double left=MAX(NSMinX(area),MIN(pointer.x-dx,NSMaxX(area)-NSWidth(frame)));
        double top=MAX(NSMinY(area)+NSHeight(frame),MIN(pointer.y+dy,NSMaxY(area)));
        [window setFrameTopLeftPoint:NSMakePoint(round(left),round(top))];
        position[0]=NSMidX(window.frame);
        position[1]=NSMaxY(window.frame);
    });
}


// WebKit can blur its own content, but the desktop belongs to the window
// server. Only put material behind the pill. The area around the mark stays clear.
void rd_widget_layout(void *handle, double width, double height, bool anchor, bool pill, bool small, bool resting, bool pinned, double savedX, double savedY) {
    NSWindow *window = (__bridge NSWindow *)handle;
    void (^layout)(void) = ^{
        NSScreen *screen = window.screen ?: NSScreen.mainScreen;
        if (anchor) {
            NSPoint mouse = NSEvent.mouseLocation;
            for (NSScreen *candidate in NSScreen.screens) {
                if (NSPointInRect(mouse, candidate.frame)) {
                    screen = candidate;
                    break;
                }
            }
        }
        BOOL usePin = NO;
        if (pinned) {
            for (NSScreen *candidate in NSScreen.screens) {
                if (NSPointInRect(NSMakePoint(savedX,savedY-1),candidate.frame)) {
                    screen=candidate;
                    usePin=YES;
                    break;
                }
            }
        }
        NSRect area = screen.visibleFrame;
        double center = usePin ? savedX : anchor ? NSMidX(area) : NSMidX(window.frame);
        double top = usePin ? savedY : anchor ? NSMaxY(area) - 5 : NSMaxY(window.frame);
        double x = MAX(NSMinX(area), MIN(round(center - width / 2), NSMaxX(area) - width));
        double y = MAX(NSMinY(area), MIN(top, NSMaxY(area)) - height);
        NSRect next = NSMakeRect(x, y, width, height);
        if (!NSEqualRects(next, window.frame))
            [window setFrame:next display:NO animate:NO];
        NSView *content = window.contentView;
        NSVisualEffectView *effect = nil;
        for (NSView *child in content.subviews) {
            if ([child.identifier isEqualToString:@"ReflexDeskBarGlass"]) {
                effect = (NSVisualEffectView *)child;
                break;
            }
        }
        if (!effect) {
            effect = [[NSVisualEffectView alloc] initWithFrame:NSZeroRect];
            effect.identifier = @"ReflexDeskBarGlass";
            effect.blendingMode = NSVisualEffectBlendingModeBehindWindow;
            effect.material = NSVisualEffectMaterialMenu;
            effect.appearance = [NSAppearance appearanceNamed:NSAppearanceNameVibrantLight];
            effect.state = NSVisualEffectStateActive;
            effect.alphaValue = 0.88;
            effect.wantsLayer = YES;
            effect.layer.masksToBounds = YES;
            [content addSubview:effect positioned:NSWindowBelow relativeTo:nil];
        }
        // Inset values match the transparent shadow gutter of the HTML.
        const CGFloat h = pill ? 32 : height - 6;
        NSRect effFrame = NSMakeRect(3, content.isFlipped ? height - 3 - h : 3, width - 6, h);
        if (!NSEqualRects(effect.frame, effFrame))
            effect.frame = effFrame;
        CGFloat radius = MIN(23, h / 2);
        if (effect.layer.cornerRadius != radius)
            effect.layer.cornerRadius = radius;
        NSAppearanceName targetAppName = resting ? NSAppearanceNameVibrantDark : NSAppearanceNameVibrantLight;
        if (![effect.appearance.name isEqualToString:targetAppName])
            effect.appearance = [NSAppearance appearanceNamed:targetAppName];
        CGFloat targetAlpha = resting ? 0.72 : 0.88;
        if (fabs(effect.alphaValue - targetAlpha) > 0.001)
            effect.alphaValue = targetAlpha;
        if (effect.hidden != small)
            effect.hidden = small;
    };
    if (NSThread.isMainThread) layout();
    else dispatch_sync(dispatch_get_main_queue(), layout);
}
static char *encoded(id object) {
    NSData *bytes = [NSJSONSerialization dataWithJSONObject:object options:0 error:nil];
    if (!bytes)
        return NULL;
    char *p = malloc(bytes.length + 1);
    if (!p)
        return NULL;
    memcpy(p, bytes.bytes, bytes.length);
    p[bytes.length] = 0;
    return p;
}
void rd_free(char *p) { free(p); }
char *rd_region(void) {
    @autoreleasepool {
        return encoded(@[NSLocale.currentLocale.regionCode ?: @""]);
    }
}
bool rd_login_browser(const char *url) {
    @autoreleasepool {
        NSURL *target = [NSURL URLWithString:[NSString stringWithUTF8String:url]];
        return target && [NSWorkspace.sharedWorkspace openURL:target];
    }
}
static NSDictionary *box(CGRect r) {
    return @{@"x" : @(r.origin.x), @"y" : @(r.origin.y), @"w" : @(r.size.width), @"h" : @(r.size.height)};
}
static NSArray *visibleWindows(void) {
    return CFBridgingRelease(CGWindowListCopyWindowInfo(
        kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements, kCGNullWindowID));
}
static CGRect windowRect(NSDictionary *d) {
    CGRect r = CGRectZero;
    CGRectMakeWithDictionaryRepresentation((__bridge CFDictionaryRef)d[(id)kCGWindowBounds], &r);
    return r;
}
static NSDictionary *windowInfo(NSDictionary *d) {
        pid_t pid = [d[(id)kCGWindowOwnerPID] intValue];
        if (pid == getpid() || [d[(id)kCGWindowLayer] intValue] != 0 ||
            [d[(id)kCGWindowAlpha] doubleValue] < 0.05)
            return nil;
        CGRect r = windowRect(d);
        if (r.size.width < 95 || r.size.height < 50)
            return nil;
        NSString *owner = d[(id)kCGWindowOwnerName] ?: @"";
        if ([@[ @"Dock", @"Window Server", @"WindowManager", @"Control Center" ] containsObject:owner])
            return nil;
        return @{
            @"id" : d[(id)kCGWindowNumber],
            @"pid" : @(pid),
            @"app" : owner,
            @"title" : d[(id)kCGWindowName] ?: @"",
            @"bounds" : box(r)
        };
}
typedef struct {
    uint32_t count;
    CGDirectDisplayID ids[32];
    CGRect bounds[32];
} RDDisplaySnapshot;
static RDDisplaySnapshot captureDisplays(void) {
    RDDisplaySnapshot snap = {0};
    if (CGGetActiveDisplayList(32, snap.ids, &snap.count) != kCGErrorSuccess) {
        snap.count = 0;
        return snap;
    }
    for (uint32_t i = 0; i < snap.count; i++)
        snap.bounds[i] = CGDisplayBounds(snap.ids[i]);
    return snap;
}
static CGDirectDisplayID displayForRectCached(CGRect window, const RDDisplaySnapshot *snap) {
    CGFloat largest = 0;
    CGDirectDisplayID best = 0;
    for (uint32_t i = 0; i < snap->count; i++) {
        CGRect part = CGRectIntersection(window, snap->bounds[i]);
        if (CGRectIsEmpty(part)) continue;
        CGFloat area = CGRectGetWidth(part) * CGRectGetHeight(part);
        if (area > largest) {
            largest = area;
            best = snap->ids[i];
        }
    }
    return best;
}
static CGDirectDisplayID displayForRect(CGRect window) {
    RDDisplaySnapshot snap = captureDisplays();
    return displayForRectCached(window, &snap);
}
static NSDictionary *displayTop(CGDirectDisplayID display) {
    RDDisplaySnapshot snap = display ? captureDisplays() : (RDDisplaySnapshot){0};
    for (NSDictionary *d in visibleWindows()) {
        NSDictionary *w = windowInfo(d);
        if (w && (!display || displayForRectCached(windowRect(d), &snap) == display)) return w;
    }
    return nil;
}
static NSDictionary *top(void) { return displayTop(0); }

// Hover takes keyboard focus while the user types. Bind page actions to the
// app they were actually using and ignore unrelated windows above it.
static NSDictionary *browserFront(void) {
    pid_t active = NSWorkspace.sharedWorkspace.frontmostApplication.processIdentifier;
    pid_t target = active == getpid() ? atomic_load(&lastExternalApp) : active;
    if (target == 0 && active == getpid()) return top();
    for (NSDictionary *window in visibleWindows()) {
        if ([window[(id)kCGWindowOwnerPID] intValue] == target) {
            NSDictionary *info = windowInfo(window);
            if (info) return info;
        }
    }
    return nil;
}
char *rd_top(void) {
    @autoreleasepool {
        NSDictionary *w = top();
        return w ? encoded(w) : NULL;
    }
}
char *rd_top_on(uint32_t display) {
    @autoreleasepool {
        NSDictionary *w = CGDisplayIsActive(display) ? displayTop(display) : nil;
        return w ? encoded(w) : NULL;
    }
}
static CGDirectDisplayID screenID(NSScreen *screen) {
    return [screen.deviceDescription[@"NSScreenNumber"] unsignedIntValue];
}
typedef void (*RDDisplayPickerCallback)(const char *, uint32_t);

@interface RDDisplayPicker : NSObject
@property(nonatomic, strong) NSMutableArray<NSPanel *> *panels;
@property(nonatomic, copy) NSString *nonce;
@property(nonatomic, assign) RDDisplayPickerCallback callback;
- (void)choose:(NSButton *)sender;
- (void)clear;
@end

@implementation RDDisplayPicker
- (void)clear {
    for (NSPanel *panel in self.panels) [panel orderOut:nil];
    [self.panels removeAllObjects];
    self.nonce = nil;
    self.callback = NULL;
}
- (void)choose:(NSButton *)sender {
    NSString *nonce = self.nonce;
    RDDisplayPickerCallback callback = self.callback;
    uint32_t display = (uint32_t)sender.tag;
    if (!nonce || !callback || !CGDisplayIsActive(display)) return;
    [self clear];
    callback(nonce.UTF8String, display);
}
@end

static RDDisplayPicker *displayPicker;

static NSPanel *pickerPanel(NSRect rect, BOOL interactive) {
    NSPanel *panel = [[NSPanel alloc] initWithContentRect:rect
        styleMask:NSWindowStyleMaskBorderless | NSWindowStyleMaskNonactivatingPanel
        backing:NSBackingStoreBuffered defer:NO];
    panel.opaque = NO;
    panel.backgroundColor = NSColor.clearColor;
    panel.level = NSStatusWindowLevel;
    panel.hidesOnDeactivate = NO;
    panel.ignoresMouseEvents = !interactive;
    panel.hasShadow = interactive;
    panel.collectionBehavior = NSWindowCollectionBehaviorCanJoinAllSpaces |
        NSWindowCollectionBehaviorFullScreenAuxiliary | NSWindowCollectionBehaviorIgnoresCycle;
    return panel;
}

void rd_source_display_picker(const char *nonce, uint32_t reference, RDDisplayPickerCallback callback) {
    NSString *token = nonce ? [NSString stringWithUTF8String:nonce] : nil;
    onMain(^{
        [displayPicker clear];
        if (!token.length || !callback) return;
        if (!displayPicker) {
            displayPicker = [RDDisplayPicker new];
            displayPicker.panels = [NSMutableArray new];
        }
        displayPicker.nonce = token;
        displayPicker.callback = callback;
        for (NSScreen *screen in NSScreen.screens) {
            CGDirectDisplayID display = screenID(screen);
            if (!display) continue;
            NSColor *accent = display == reference ? NSColor.systemOrangeColor : NSColor.systemBlueColor;
            NSRect frame = NSInsetRect(screen.visibleFrame, 4., 4.);
            NSPanel *outline = pickerPanel(frame, NO);
            outline.contentView.wantsLayer = YES;
            outline.contentView.layer.borderColor = accent.CGColor;
            outline.contentView.layer.borderWidth = 3.;
            outline.contentView.layer.cornerRadius = 12.;
            [displayPicker.panels addObject:outline];
            [outline orderFrontRegardless];

            NSPanel *chip = pickerPanel(NSMakeRect(NSMidX(frame) - 124., NSMaxY(frame) - 53., 248., 50.), YES);
            chip.contentView.wantsLayer = YES;
            chip.contentView.layer.backgroundColor = NSColor.windowBackgroundColor.CGColor;
            chip.contentView.layer.borderColor = accent.CGColor;
            chip.contentView.layer.borderWidth = 2.;
            chip.contentView.layer.cornerRadius = 12.;
            NSString *name = display == reference ? @"Hover last looked here"
                : (display == CGMainDisplayID() ? @"Main display" : @"Secondary display");
            NSTextField *label = [NSTextField labelWithString:name];
            label.frame = NSMakeRect(11., 31., 226., 15.);
            label.alignment = NSTextAlignmentCenter;
            label.font = [NSFont systemFontOfSize:11. weight:NSFontWeightMedium];
            [chip.contentView addSubview:label];
            NSButton *choose = [NSButton buttonWithTitle:@"Use this display" target:displayPicker action:@selector(choose:)];
            choose.frame = NSMakeRect(12., 5., 224., 24.);
            choose.bezelStyle = NSBezelStyleRounded;
            choose.tag = display;
            choose.accessibilityLabel = [NSString stringWithFormat:@"Use this display: %@", name];
            [chip.contentView addSubview:choose];
            [displayPicker.panels addObject:chip];
            [chip orderFrontRegardless];
        }
    });
}

char *rd_displays(bool listWindows) {
    @autoreleasepool {
        NSMutableArray *result = [NSMutableArray new];
        onMain(^{
            CGDirectDisplayID widget = screenID(hoverWidget.screen);
            for (NSScreen *screen in NSScreen.screens) {
                CGDirectDisplayID sid = screenID(screen);
                if (!sid) continue;
                [result addObject:@{@"id":@(sid), @"name":screen.localizedName ?: @"Display",
                    @"primary":sid == CGMainDisplayID() ? @YES : @NO,
                    @"widget":sid == widget ? @YES : @NO,
                    @"windows":[NSMutableArray new]}];
            }
        });
        if (listWindows) {
            RDDisplaySnapshot snap = captureDisplays();
            for (NSDictionary *d in visibleWindows()) {
                NSDictionary *w = windowInfo(d);
                if (!w) continue;
                CGDirectDisplayID sid = displayForRectCached(windowRect(d), &snap);
                for (NSDictionary *screen in result)
                    if ([screen[@"id"] unsignedIntValue] == sid) {
                        [screen[@"windows"] addObject:w];
                        break;
                    }
            }
        }
        return encoded(result);
    }
}

static id attribute(AXUIElementRef e, NSString *k) {
    CFTypeRef result = NULL;
    return AXUIElementCopyAttributeValue(e, (__bridge CFStringRef)k, &result) == kAXErrorSuccess
               ? CFBridgingRelease(result)
               : nil;
}
static NSString *validText(id v) {
    if (![v isKindOfClass:NSString.class])
        return @"";
    NSString *s = [v stringByTrimmingCharactersInSet:NSCharacterSet.whitespaceAndNewlineCharacterSet];
    return s.length > 1600 ? [s substringToIndex:1600] : s;
}
static NSArray *browserAttributes(AXUIElementRef element) {
    static NSArray *names;
    static dispatch_once_t once;
    dispatch_once(&once, ^{ names = @[@"AXRole", @"AXChildren", @"AXURL"]; });
    CFArrayRef values = NULL;
    if (AXUIElementCopyMultipleAttributeValues(element, (__bridge CFArrayRef)names, 0, &values) != kAXErrorSuccess)
        return nil;
    return CFBridgingRelease(values);
}

static NSString *browserAddress(id value) {
    return [value isKindOfClass:NSURL.class] ? [value absoluteString] : validText(value);
}

// Use only the focused document for a navigation receipt. No screenshots,
// clipboard, browser scripting permission or enumeration of background tabs.
static NSString *documentAddress(AXUIElementRef window) {
    NSString *docStr = browserAddress(attribute(window, @"AXDocument"));
    if ([docStr hasPrefix:@"https://"] || [docStr hasPrefix:@"http://"])
        return docStr;
    static NSSet *skipRoles;
    static dispatch_once_t once;
    dispatch_once(&once, ^{
        skipRoles = [NSSet setWithArray:@[
            @"AXToolbar", @"AXTab", @"AXRadioButton", @"AXMenu", @"AXMenuBar",
            @"AXButton", @"AXStaticText", @"AXScrollBar", @"AXSplitter", @"AXImage", @"AXGrowArea"
        ]];
    });
    NSMutableArray *queue = [NSMutableArray arrayWithObject:(__bridge id)window];
    CFAbsoluteTime start = CFAbsoluteTimeGetCurrent();
    for (NSUInteger pos = 0; pos < queue.count && pos < 320 && CFAbsoluteTimeGetCurrent() - start < .20; pos++) {
        AXUIElementRef element = (__bridge AXUIElementRef)queue[pos];
        NSArray *arr = browserAttributes(element);
        if (arr.count < 3) continue;
        NSString *role = validText(arr[0]);
        if ([role isEqual:@"AXWebArea"]) return browserAddress(arr[2]);
        // Safari's focused web area is a child of AXTabGroup. Skip the
        // individual tab controls, not the container of the active document.
        if ([skipRoles containsObject:role])
            continue;
        if ([arr[1] isKindOfClass:NSArray.class]) {
            for (id child in (NSArray *)arr[1]) {
                if (queue.count >= 480) break;
                [queue addObject:child];
            }
        }
    }
    return @"";
}
static BOOL isBrowserBundle(NSString *bundle) {
    if (!bundle.length) return NO;
    NSString *low = bundle.lowercaseString;
    return [low containsString:@"chrome"] || [low containsString:@"safari"] ||
           [low containsString:@"edge"] || [low containsString:@"brave"] ||
           [low containsString:@"firefox"] || [low containsString:@"thebrowser"];
}
static _Atomic bool incognitoShieldOn = true;
void rd_set_incognito_shield(bool on) { atomic_store(&incognitoShieldOn, on); }
static bool titleMentionsPrivate(NSString *text) {
    if (!text.length) return false;
    NSString *lower = text.lowercaseString;
    return [lower containsString:@"incognito"] ||
           [lower containsString:@"inprivate"] ||
           [lower containsString:@"private browsing"] ||
           [lower containsString:@"private window"] ||
           [lower containsString:@"private session"] ||
           [lower containsString:@"tor browser"];
}
static bool chromeLabelIsPrivate(NSString *text) {
    if (!text.length) return false;
    NSString *trimmed = [[text stringByTrimmingCharactersInSet:NSCharacterSet.whitespaceAndNewlineCharacterSet] lowercaseString];
    if (!trimmed.length) return false;
    if (titleMentionsPrivate(trimmed)) return true;
    return [trimmed isEqual:@"private"] ||
           [trimmed isEqual:@"incognito"] ||
           [trimmed isEqual:@"inprivate"] ||
           [trimmed isEqual:@"tor"] ||
           [trimmed hasPrefix:@"incognito "] ||
           [trimmed hasSuffix:@" incognito"] ||
           [trimmed hasPrefix:@"private browsing"] ||
           [trimmed isEqual:@"leave incognito"] ||
           [trimmed isEqual:@"close incognito"];
}
// Inspect only browser window chrome (never AXWebArea page content) so browsers
// that omit "Incognito" or "Private" from AXTitle (such as Safari Private
// Browsing or Chrome on macOS) are caught before any text or pixels are read.
static bool browserWindowIsPrivate(AXUIElementRef window) {
    // An incomplete check cannot authorize reading a page or taking pixels.
    if (!window) return true;
    if (titleMentionsPrivate(validText(attribute(window, @"AXTitle"))) ||
        titleMentionsPrivate(validText(attribute(window, @"AXDescription"))))
        return true;
    NSMutableArray *queue = [NSMutableArray arrayWithObject:(__bridge id)window];
    CFAbsoluteTime start = CFAbsoluteTimeGetCurrent();
    for (NSUInteger i = 0; i < queue.count; i++) {
        if (CFAbsoluteTimeGetCurrent() - start >= 0.20) return true;
        AXUIElementRef el = (__bridge AXUIElementRef)queue[i];
        NSString *role = validText(attribute(el, @"AXRole"));
        if (!role.length) return true;
        if ([role isEqual:@"AXWebArea"] || [role isEqual:@"AXScrollArea"] ||
            [role isEqual:@"AXMenuBar"] || [role isEqual:@"AXMenu"])
            continue;
        if (i > 0 && ([role isEqual:@"AXButton"] || [role isEqual:@"AXMenuButton"] ||
                      [role isEqual:@"AXPopUpButton"] || [role isEqual:@"AXStaticText"] ||
                      [role isEqual:@"AXGroup"] || [role isEqual:@"AXToolbar"])) {
            if (chromeLabelIsPrivate(validText(attribute(el, @"AXTitle"))) ||
                chromeLabelIsPrivate(validText(attribute(el, @"AXDescription"))) ||
                chromeLabelIsPrivate(validText(attribute(el, @"AXHelp"))) ||
                chromeLabelIsPrivate(validText(attribute(el, @"AXValue"))))
                return true;
        }
        id children = attribute(el, @"AXChildren");
        if (!i && (![children isKindOfClass:NSArray.class] || ![children count])) return true;
        if ([children isKindOfClass:NSArray.class]) {
            for (id child in (NSArray *)children) {
                if (queue.count >= 512) return true;
                [queue addObject:child];
            }
        }
    }
    return false;
}
char *rd_launch_info(uint32_t expectedBrowser) {
    @autoreleasepool {
        NSRunningApplication *app = NSWorkspace.sharedWorkspace.frontmostApplication;
        // Typing in the floating command bar makes us frontmost. For an
        // explicit on-page request, bind the browser to the top external window.
        BOOL ours = app.processIdentifier == getpid();
        NSDictionary *behind = ours ? top() : nil;
        if (ours) app = [NSRunningApplication runningApplicationWithProcessIdentifier:[behind[@"pid"] intValue]];
        pid_t pid = app.processIdentifier;
        if (!app || pid == getpid()) return NULL;
        NSString *title = @"", *document = @"";
        BOOL wantDoc = (expectedBrowser == UINT32_MAX && isBrowserBundle(app.bundleIdentifier)) ||
                       (expectedBrowser != 0 && expectedBrowser != UINT32_MAX && (uint32_t)pid == expectedBrowser);
        if (wantDoc && AXIsProcessTrusted()) {
            AXUIElementRef process = AXUIElementCreateApplication(pid);
            AXUIElementSetMessagingTimeout(process, 0.08);
            if ([app.bundleIdentifier isEqual:@"com.google.Chrome"])
                AXUIElementSetAttributeValue(process, CFSTR("AXEnhancedUserInterface"), kCFBooleanTrue);
            id win = attribute(process, @"AXFocusedWindow");
            if (win) {
                AXUIElementRef window = (__bridge AXUIElementRef)win;
                title = validText(attribute(window, @"AXTitle"));
                if (!atomic_load(&incognitoShieldOn) || !browserWindowIsPrivate(window))
                    document = documentAddress(window);
                else
                    title = @"";
            }
            CFRelease(process);
        }
        NSDictionary *frontWindow = top();
        if (ours) {
            if (NSWorkspace.sharedWorkspace.frontmostApplication.processIdentifier != getpid() ||
                ![behind[@"id"] isEqual:frontWindow[@"id"]]) return NULL;
        } else if (pid != NSWorkspace.sharedWorkspace.frontmostApplication.processIdentifier) return NULL;
        return encoded(@{@"app":app.localizedName ?: @"", @"pid":@(pid),
                         @"title":title, @"document":document ?: @"",
                         @"window": [frontWindow[@"pid"] intValue] == pid ? frontWindow[@"id"] : @0});
    }
}
static CGRect boundsOf(id position, id size) {
    CGPoint p = {0};
    CGSize s = {0};
    if (position && CFGetTypeID((__bridge CFTypeRef)position) == AXValueGetTypeID())
        AXValueGetValue((__bridge AXValueRef)position, kAXValueCGPointType, &p);
    if (size && CFGetTypeID((__bridge CFTypeRef)size) == AXValueGetTypeID())
        AXValueGetValue((__bridge AXValueRef)size, kAXValueCGSizeType, &s);
    return CGRectMake(p.x, p.y, s.width, s.height);
}
static CGRect axBounds(AXUIElementRef e) {
    return boundsOf(attribute(e, @"AXPosition"), attribute(e, @"AXSize"));
}

static BOOL pidAlreadyEnhanced(pid_t pid);

@interface RDBrowserNode : NSObject
@property(nonatomic, strong) id element;
@property(nonatomic, strong) NSMutableDictionary *link;
@property(nonatomic, strong) RDBrowserNode *parent;
@property(nonatomic) NSUInteger article;
@property(nonatomic) NSUInteger order;
@property(nonatomic) NSUInteger sibling;
@property(nonatomic) BOOL heading;
@property(nonatomic) BOOL navigation;
@property(nonatomic) BOOL containsLink;
@end
@implementation RDBrowserNode
@end

static NSArray *linkAttributes(AXUIElementRef element) {
    static NSArray *names;
    static dispatch_once_t once;
    dispatch_once(&once, ^{
        names = @[@"AXRole", @"AXChildren", @"AXURL", @"AXSubrole", @"AXTitle", @"AXDescription", @"AXValue"];
    });
    CFArrayRef values = NULL;
    if (AXUIElementCopyMultipleAttributeValues(element, (__bridge CFArrayRef)names, 0, &values) != kAXErrorSuccess)
        return nil;
    return CFBridgingRelease(values);
}

// A section label can be a heading or styled text. Find its nearest
// containing branch followed by an uninterrupted run of headline cards.
static void markTopHeadlines(NSArray<RDBrowserNode *> *labels, NSArray<RDBrowserNode *> *links) {
    for (RDBrowserNode *label in labels) {
        if (label.containsLink) continue;
        RDBrowserNode *header = label;
        for (NSUInteger depth = 0; header.parent && depth < 4; depth++, header = header.parent) {
            NSMutableDictionary<NSNumber *, NSMutableArray<RDBrowserNode *> *> *cards = [NSMutableDictionary new];
            for (RDBrowserNode *link in links) {
                if (link.order <= header.order || ![link.link[@"heading"] boolValue]) continue;
                RDBrowserNode *card = link;
                while (card.parent && card.parent != header.parent) card = card.parent;
                if (!card.parent || card.sibling <= header.sibling) continue;
                NSNumber *key = @(card.sibling);
                if (!cards[key]) cards[key] = [NSMutableArray new];
                [cards[key] addObject:link];
            }
            NSUInteger position = header.sibling + 1;
            if (!cards[@(position)]) continue;
            for (; cards[@(position)]; position++)
                for (RDBrowserNode *link in cards[@(position)]) link.link[@"top_headline"] = @YES;
            break;
        }
    }
}

// Walk the active document only. Browser chrome and embedded pages do not
// contribute candidates. AX roles describe the page, independent of its host.
static NSArray *browserLinks(id document, bool *restricted) {
    RDBrowserNode *root = [RDBrowserNode new];
    root.element = document;
    NSMutableArray<RDBrowserNode *> *stack = [NSMutableArray arrayWithObject:root];
    NSMutableArray *links = [NSMutableArray new];
    NSMutableArray<RDBrowserNode *> *linkNodes = [NSMutableArray new], *pinBadges = [NSMutableArray new];
    NSMutableArray<RDBrowserNode *> *headlineLabels = [NSMutableArray new];
    NSUInteger articles = 0;
    CFAbsoluteTime start = CFAbsoluteTimeGetCurrent();
    for (NSUInteger visited = 0; stack.count && visited < 6000 && CFAbsoluteTimeGetCurrent() - start < 2.; visited++) {
        RDBrowserNode *node = stack.lastObject;
        [stack removeLastObject];
        node.order = visited;
        NSArray *values = linkAttributes((__bridge AXUIElementRef)node.element);
        if (values.count != 7) continue;
        NSString *role = validText(values[0]);
        NSString *subrole = validText(values[3]);
        if ([role isEqual:@"AXWebArea"] && node != root) continue;
        if ([subrole isEqual:@"AXSecureTextField"]) {
            *restricted = true;
            return nil;
        }
        if ([role isEqual:@"AXArticle"] || [subrole isEqual:@"AXDocumentArticle"] || [subrole isEqual:@"AXArticle"])
            node.article = ++articles;
        if ([role isEqual:@"AXHeading"]) node.heading = YES;
        if ([subrole isEqual:@"AXLandmarkNavigation"] || [subrole isEqual:@"AXLandmarkBanner"] ||
            [subrole isEqual:@"AXLandmarkContentInfo"] || [subrole isEqual:@"AXLandmarkComplementary"])
            node.navigation = YES;
        NSString *label = validText(values[4]);
        if (!label.length) label = validText(values[5]);
        if (!node.navigation && !node.link && !node.article && headlineLabels.count < 16 &&
            ([role isEqual:@"AXHeading"] || [role isEqual:@"AXStaticText"])) {
            NSString *text = [(label.length ? label : validText(values[6]))
                stringByTrimmingCharactersInSet:NSCharacterSet.whitespaceAndNewlineCharacterSet].lowercaseString;
            if ([text isEqual:@"top headlines"] || [text isEqual:@"top stories"] || [text isEqual:@"top news"])
                [headlineLabels addObject:node];
        }
        if (!node.navigation && ([role isEqual:@"AXStaticText"] || [role isEqual:@"AXImage"])) {
            for (id raw in @[values[4], values[5], values[6]]) {
                NSString *badge = validText(raw).lowercaseString;
                if ([badge isEqual:@"pinned"] || [badge isEqual:@"pinned post"] || [badge isEqual:@"pinned message"]) {
                    [pinBadges addObject:node];
                    break;
                }
            }
        }
        if ([role isEqual:@"AXLink"]) {
            NSString *address = browserAddress(values[2]);
            if (address.length) {
                node.link = [@{@"url":address, @"label":label, @"article":@(node.article),
                    @"heading":@(node.heading), @"navigation":@(node.navigation)} mutableCopy];
                [links addObject:node.link];
                if (!node.navigation) {
                    [linkNodes addObject:node];
                    for (RDBrowserNode *ancestor = node; ancestor && !ancestor.containsLink; ancestor = ancestor.parent)
                        ancestor.containsLink = YES;
                }
            }
        } else if (node.link) {
            if (node.heading) node.link[@"heading"] = @YES;
            if ([role isEqual:@"AXStaticText"] || [role isEqual:@"AXHeading"]) {
                if (!label.length) label = validText(values[6]);
                NSString *previous = node.link[@"label"];
                if (label.length && previous.length < 220 && ![previous containsString:label])
                    node.link[@"label"] = previous.length ? [NSString stringWithFormat:@"%@ %@", previous, label] : label;
            }
        }
        if ([values[1] isKindOfClass:NSArray.class]) {
            NSArray *children = values[1];
            NSUInteger sibling = children.count;
            for (id child in children.reverseObjectEnumerator) {
                if (stack.count >= 6000) return nil;
                RDBrowserNode *next = [RDBrowserNode new];
                next.element = child;
                next.parent = node;
                next.sibling = --sibling;
                next.article = node.article;
                next.heading = node.heading;
                next.navigation = node.navigation;
                next.link = node.link;
                [stack addObject:next];
            }
        }
    }
    // Attach a badge to links in its article, or the smallest nearby card
    // containing both the badge and links on pages without article roles.
    NSMutableSet<RDBrowserNode *> *pinnedCards = [NSMutableSet new];
    for (RDBrowserNode *badge in pinBadges) {
        RDBrowserNode *card = badge;
        if (badge.article) {
            while (card.parent.article == badge.article) card = card.parent;
        } else {
            for (int level = 0; level < 3 && card && !card.containsLink; level++) card = card.parent;
        }
        if (card && card != root && card.containsLink) {
            [pinnedCards addObject:card];
        } else {
            // Chromium can flatten anonymous cards into direct siblings.
            // In that case bind a badge only to the immediately following link.
            for (RDBrowserNode *link in linkNodes) {
                if (link.order <= badge.order) continue;
                if ((link.parent == badge.parent || link.parent == card) && link.order - badge.order <= 4)
                    [pinnedCards addObject:link];
                break;
            }
        }
    }
    if (pinnedCards.count) {
        for (RDBrowserNode *link in linkNodes) {
            for (RDBrowserNode *ancestor = link; ancestor; ancestor = ancestor.parent) {
                if (![pinnedCards containsObject:ancestor]) continue;
                link.link[@"pinned"] = @YES;
                break;
            }
        }
    }
    if (!stack.count && headlineLabels.count) markTopHeadlines(headlineLabels, linkNodes);
    return stack.count ? nil : links;
}

static NSArray *browserTabs(AXUIElementRef group, NSArray *children) {
    id exposed = attribute(group, @"AXTabs");
    if ([exposed isKindOfClass:NSArray.class] && [exposed count]) return exposed;
    NSMutableArray *tabs = [NSMutableArray new];
    id values = children ?: attribute(group, @"AXChildren");
    if (![values isKindOfClass:NSArray.class]) return tabs;
    for (id child in values) {
        NSString *role = validText(attribute((__bridge AXUIElementRef)child, @"AXRole"));
        if ([role isEqual:@"AXTab"] || [role isEqual:@"AXRadioButton"]) [tabs addObject:child];
    }
    return tabs;
}

// AX elements retain their identity across observations, including reordering.
// These tokens are local to this process and never identify a tab by its title.
static NSArray<NSNumber *> *browserTabIDs(NSArray *tabs, BOOL registerTabs) {
    static os_unfair_lock lock = OS_UNFAIR_LOCK_INIT;
    static CFMutableDictionaryRef tokens;
    static uint64_t nextToken;
    NSMutableArray<NSNumber *> *result = [NSMutableArray arrayWithCapacity:tabs.count];
    os_unfair_lock_lock(&lock);
    if (!tokens) tokens = CFDictionaryCreateMutable(NULL, 0, &kCFTypeDictionaryKeyCallBacks, &kCFTypeDictionaryValueCallBacks);
    for (id tab in tabs) {
        if (CFGetTypeID((__bridge CFTypeRef)tab) != AXUIElementGetTypeID()) break;
        NSNumber *token = (__bridge NSNumber *)CFDictionaryGetValue(tokens, (__bridge CFTypeRef)tab);
        if (!token && registerTabs && CFDictionaryGetCount(tokens) < 16384) {
            token = @(++nextToken);
            CFDictionarySetValue(tokens, (__bridge CFTypeRef)tab, (__bridge CFTypeRef)token);
        }
        if (!token && registerTabs) break;
        [result addObject:token ?: @0];
    }
    os_unfair_lock_unlock(&lock);
    return result.count == tabs.count ? result : @[];
}

static os_unfair_lock browserSourceLock = OS_UNFAIR_LOCK_INIT;
static id browserSourceWindow;
static pid_t browserSourcePID;
static uint32_t browserSourceID;
static uint32_t browserSourceDisplay;
static pid_t browserSourceForeground;

static id standardWindowForBounds(AXUIElementRef app, NSDictionary *front) {
    NSDictionary *b = front[@"bounds"];
    CGRect expected = CGRectMake([b[@"x"] doubleValue], [b[@"y"] doubleValue],
                                 [b[@"w"] doubleValue], [b[@"h"] doubleValue]);
    if (CGRectIsEmpty(expected)) return nil;
    id match = nil;
    for (id entry in attribute(app, @"AXWindows")) {
        AXUIElementRef element = (__bridge AXUIElementRef)entry;
        if (![attribute(element, @"AXSubrole") isEqual:@"AXStandardWindow"]) continue;
        CGRect r = axBounds(element);
        if (fabs(r.origin.x - expected.origin.x) <= 4 &&
            fabs(r.origin.y - expected.origin.y) <= 4 &&
            fabs(r.size.width - expected.size.width) <= 4 &&
            fabs(r.size.height - expected.size.height) <= 4) {
            if (match) return nil;
            match = entry;
        }
    }
    return match;
}

// Chrome's suggestions and other transient browser panels can be listed
// before the selected document's window. Match only normal browser windows.
static id displayBrowserWindow(AXUIElementRef app, pid_t pid, uint32_t display,
                               NSDictionary **matched) {
    if ([displayTop(display)[@"pid"] intValue] != pid) return nil;
    RDDisplaySnapshot screens = captureDisplays();
    for (NSDictionary *entry in visibleWindows()) {
        if ([entry[(id)kCGWindowOwnerPID] intValue] != pid ||
            displayForRectCached(windowRect(entry), &screens) != display) continue;
        NSDictionary *candidate = windowInfo(entry);
        if (!candidate) continue;
        id window = standardWindowForBounds(app, candidate);
        if (window) {
            if (matched) *matched = candidate;
            return window;
        }
    }
    return nil;
}

char *rd_browser_page(bool readLinks, uint32_t display) {
    @autoreleasepool {
        if (!AXIsProcessTrusted() || (display && !CGDisplayIsActive(display))) return NULL;
        NSDictionary *front = display ? displayTop(display) : browserFront();
        pid_t pid = [front[@"pid"] intValue];
        pid_t active = NSWorkspace.sharedWorkspace.frontmostApplication.processIdentifier;
        NSRunningApplication *browser = [NSRunningApplication runningApplicationWithProcessIdentifier:pid];
        if ((!display && active != pid && active != getpid()) || !isBrowserBundle(browser.bundleIdentifier)) return NULL;
        AXUIElementRef app = AXUIElementCreateApplication(pid);
        AXUIElementSetMessagingTimeout(app, .10);
        if (!pidAlreadyEnhanced(pid)) {
            AXUIElementSetAttributeValue(app, CFSTR("AXEnhancedUserInterface"), kCFBooleanTrue);
            AXUIElementSetAttributeValue(app, CFSTR("AXManualAccessibility"), kCFBooleanTrue);
        }
        id window = display ? displayBrowserWindow(app, pid, display, &front) : attribute(app, @"AXFocusedWindow");
        if (!window) { CFRelease(app); return NULL; }
        AXUIElementRef focused = (__bridge AXUIElementRef)window;
        NSString *title = validText(attribute(focused, @"AXTitle"));
        if (atomic_load(&incognitoShieldOn) && browserWindowIsPrivate(focused)) {
            CFRelease(app);
            return NULL;
        }
        id document = nil;
        NSString *address = @"";
        NSArray *tabs = @[];
        NSMutableArray *queue = [NSMutableArray arrayWithObject:window];
        CFAbsoluteTime start = CFAbsoluteTimeGetCurrent();
        for (NSUInteger i = 0; i < queue.count && i < 320 && CFAbsoluteTimeGetCurrent() - start < .25; i++) {
            id node = queue[i];
            AXUIElementRef element = (__bridge AXUIElementRef)node;
            NSArray *values = browserAttributes(element);
            if (values.count != 3) continue;
            NSString *role = validText(values[0]);
            if ([role isEqual:@"AXWebArea"]) {
                if (!document) {
                    document = node;
                    address = browserAddress(values[2]);
                }
                if (tabs.count) break;
                continue;
            }
            NSArray *children = [values[1] isKindOfClass:NSArray.class] ? values[1] : @[];
            if ([role isEqual:@"AXTabGroup"]) {
                NSArray *found = browserTabs(element, children);
                if (found.count) tabs = found;
                if (document && tabs.count) break;
            }
            if ([role isEqual:@"AXToolbar"] || [role isEqual:@"AXMenuBar"] ||
                [role isEqual:@"AXRadioButton"] || [role isEqual:@"AXTab"]) continue;
            for (id child in children) {
                if (queue.count >= 480) break;
                [queue addObject:child];
            }
        }
        NSArray *links = nil;
        bool restricted = false;
        NSString *scheme = [NSURL URLWithString:address].scheme.lowercaseString;
        if (readLinks && document && ([scheme isEqual:@"https"] || [scheme isEqual:@"http"])) {
            links = browserLinks(document, &restricted);
            if (![browserAddress(attribute((__bridge AXUIElementRef)document, @"AXURL")) isEqual:address])
                links = nil;
        }
        NSDictionary *current = nil;
        id selected = display ? displayBrowserWindow(app, pid, display, &current) : attribute(app, @"AXFocusedWindow");
        if (!display) current = browserFront();
        BOOL sameWindow = [current[@"id"] isEqual:front[@"id"]] && [selected isEqual:window];
        CFRelease(app);
        pid_t after = NSWorkspace.sharedWorkspace.frontmostApplication.processIdentifier;
        if (!sameWindow || (display ? after != active : (after != pid && after != getpid())))
            return NULL;
        if (readLinks) {
            os_unfair_lock_lock(&browserSourceLock);
            browserSourceWindow = links && !restricted ? window : nil;
            browserSourcePID = pid;
            browserSourceID = [front[@"id"] unsignedIntValue];
            browserSourceDisplay = display;
            browserSourceForeground = active;
            os_unfair_lock_unlock(&browserSourceLock);
        }
        NSMutableDictionary *info = [front mutableCopy];
        if (title.length) info[@"title"] = title;
        return encoded(@{@"window":info, @"document":address ?: @"", @"tabs":@(tabs.count), @"tab_ids":browserTabIDs(tabs, YES),
                         @"links":links ?: NSNull.null, @"restricted":@(restricted)});
    }
}

// Classification can last long enough for Chrome to select a different
// window. Restore only the captured window and its still-selected document.
bool rd_restore_browser_source(int pid, uint32_t wid, const char *document) {
    @autoreleasepool {
        pid_t active = NSWorkspace.sharedWorkspace.frontmostApplication.processIdentifier;
        os_unfair_lock_lock(&browserSourceLock);
        id source = browserSourcePID == pid && browserSourceID == wid ? browserSourceWindow : nil;
        uint32_t display = browserSourceDisplay;
        pid_t wasForeground = browserSourceForeground;
        os_unfair_lock_unlock(&browserSourceLock);
        if (!source) return false;
        if (display) {
            if (!CGDisplayIsActive(display) || (active != pid && active != wasForeground)) return false;
            AXUIElementRef app = AXUIElementCreateApplication(pid);
            AXUIElementSetMessagingTimeout(app, .1);
            NSDictionary *front = nil;
            id selected = displayBrowserWindow(app, pid, display, &front);
            CFRelease(app);
            if (![selected isEqual:source] || [front[@"id"] unsignedIntValue] != wid) return false;
        } else if (active != pid && (active != getpid() || atomic_load(&lastExternalApp) != pid)) {
            return false;
        }
        AXUIElementRef window = (__bridge AXUIElementRef)source;
        NSString *expected = [NSString stringWithUTF8String:document];
        if (!expected.length || ![documentAddress(window) isEqual:expected]) return false;
        NSRunningApplication *browser = [NSRunningApplication runningApplicationWithProcessIdentifier:pid];
        if (!isBrowserBundle(browser.bundleIdentifier)) return false;
        if (NSWorkspace.sharedWorkspace.frontmostApplication.processIdentifier != active) return false;
        if (active != pid && display) {
            // Cooperative activation can report success while another app
            // keeps focus on the other display. Ask Launch Services to bring
            // the running browser forward, then verify the exact window.
            NSURL *bundle = browser.bundleURL;
            if (!bundle || [NSRunningApplication runningApplicationsWithBundleIdentifier:browser.bundleIdentifier].count != 1)
                return false;
            NSWorkspaceOpenConfiguration *config = [NSWorkspaceOpenConfiguration configuration];
            config.activates = YES;
            config.addsToRecentItems = NO;
            config.promptsUserIfNeeded = NO;
            dispatch_semaphore_t completed = dispatch_semaphore_create(0);
            __block BOOL activated = NO;
            [NSWorkspace.sharedWorkspace openApplicationAtURL:bundle configuration:config
                completionHandler:^(NSRunningApplication *target, NSError *error) {
                    activated = !error && target.processIdentifier == pid;
                    dispatch_semaphore_signal(completed);
                }];
            if (dispatch_semaphore_wait(completed, dispatch_time(DISPATCH_TIME_NOW, NSEC_PER_SEC)) || !activated)
                return false;
            pid_t foreground = NSWorkspace.sharedWorkspace.frontmostApplication.processIdentifier;
            if (foreground != pid && foreground != active) return false;
        } else if (active != pid && ![browser activateWithOptions:0]) {
            return false;
        }
        if (AXUIElementPerformAction(window, kAXRaiseAction) != kAXErrorSuccess) return false;
        AXUIElementSetAttributeValue(window, kAXMainAttribute, kCFBooleanTrue);
        for (unsigned i = 0; i < 16; i++) {
            active = NSWorkspace.sharedWorkspace.frontmostApplication.processIdentifier;
            if (active != pid && active != getpid() && (!display || active != wasForeground)) return false;
            NSDictionary *front = browserFront();
            if (active == pid && [front[@"pid"] intValue] == pid && [front[@"id"] unsignedIntValue] == wid)
                return true;
            usleep(15000);
        }
        return false;
    }
}
bool rd_place_launch(int pid, uint32_t wid, uint32_t display, const char *document) {
    @autoreleasepool {
        if (!AXIsProcessTrusted() || !wid || !CGDisplayIsActive(display) ||
            NSWorkspace.sharedWorkspace.frontmostApplication.processIdentifier != pid ||
            [top()[@"id"] unsignedIntValue] != wid)
            return false;
        AXUIElementRef app = AXUIElementCreateApplication(pid);
        AXUIElementSetMessagingTimeout(app, .12);
        id focused = attribute(app, @"AXFocusedWindow");
        if (!focused) { CFRelease(app); return false; }
        AXUIElementRef window = (__bridge AXUIElementRef)focused;
        CGRect bounds = axBounds(window);
        NSString *expected = [NSString stringWithUTF8String:document];
        if (CGRectIsEmpty(bounds) || ![attribute(window, @"AXSubrole") isEqual:@"AXStandardWindow"] ||
            (atomic_load(&incognitoShieldOn) && browserWindowIsPrivate(window)) ||
            (expected.length && ![documentAddress(window) isEqual:expected])) {
            CFRelease(app);
            return false;
        }
        if (displayForRect(bounds) == display) { CFRelease(app); return true; }
        __block CGRect work = CGRectNull;
        onMain(^{
            CGFloat height = CGRectGetHeight(CGDisplayBounds(CGMainDisplayID()));
            for (NSScreen *screen in NSScreen.screens) {
                if (screenID(screen) != display) continue;
                NSRect usable = screen.visibleFrame;
                work = CGRectMake(NSMinX(usable), height - NSMaxY(usable), NSWidth(usable), NSHeight(usable));
                break;
            }
        });
        if (CGRectIsNull(work) || [top()[@"id"] unsignedIntValue] != wid ||
            ![attribute(app, @"AXFocusedWindow") isEqual:focused] ||
            NSWorkspace.sharedWorkspace.frontmostApplication.processIdentifier != pid) {
            CFRelease(app);
            return false;
        }
        CGPoint position = CGPointMake(work.origin.x + MAX(0, (work.size.width - bounds.size.width) / 2),
                                       work.origin.y + MAX(0, (work.size.height - bounds.size.height) / 2));
        AXValueRef value = AXValueCreate(kAXValueCGPointType, &position);
        bool moved = value && AXUIElementSetAttributeValue(window, kAXPositionAttribute, value) == kAXErrorSuccess;
        if (value) CFRelease(value);
        for (int attempt = 0; moved && attempt < 12; attempt++) {
            if (![attribute(app, @"AXFocusedWindow") isEqual:focused] ||
                NSWorkspace.sharedWorkspace.frontmostApplication.processIdentifier != pid) break;
            if (displayForRect(axBounds(window)) == display) { CFRelease(app); return true; }
            usleep(10000);
        }
        CFRelease(app);
        return false;
    }
}
char *rd_browser_executable(const char *bundle) {
    @autoreleasepool {
        NSURL *url = [NSWorkspace.sharedWorkspace URLForApplicationWithBundleIdentifier:
                      [NSString stringWithUTF8String:bundle]];
        NSString *executable = url ? [NSBundle bundleWithURL:url].executablePath : nil;
        return executable ? encoded(@[executable]) : NULL;
    }
}
static NSArray *readAttributes(AXUIElementRef e) {
    static NSArray *names;
    static dispatch_once_t once;
    dispatch_once(&once, ^{
      names = @[
          @"AXRole", @"AXSubrole", @"AXTitle", @"AXDescription", @"AXValue", @"AXPosition", @"AXSize",
          @"AXEnabled", @"AXChildren", @"AXHelp", @"AXPlaceholderValue", @"AXURL"
      ];
    });
    CFArrayRef values = NULL;
    if (AXUIElementCopyMultipleAttributeValues(e, (__bridge CFArrayRef)names, 0, &values) != kAXErrorSuccess)
        return nil;
    return CFBridgingRelease(values);
}
// After a user-authorized Grok submission, only the selected X document
// of the same browser can supply a public post. Never switch tabs or take focus.
char *rd_post_info(int pid) {
    @autoreleasepool {
        NSRunningApplication *browser = [NSRunningApplication runningApplicationWithProcessIdentifier:pid];
        if (!browser || !AXIsProcessTrusted())
            return NULL;
        AXUIElementRef app = AXUIElementCreateApplication(pid);
        AXUIElementSetMessagingTimeout(app, .12);
        id win = attribute(app, @"AXFocusedWindow");
        CFRelease(app);
        if (!win)
            return NULL;
        AXUIElementRef window = (__bridge AXUIElementRef)win;
        if (atomic_load(&incognitoShieldOn) && browserWindowIsPrivate(window)) return NULL;
        NSString *title = validText(attribute(window, @"AXTitle"));
        if ([title localizedCaseInsensitiveContainsString:@"private"] ||
            [title localizedCaseInsensitiveContainsString:@"incognito"])
            return NULL;
        NSString *url = documentAddress(window);
        if (![url hasPrefix:@"https://x.com/"])
            return NULL;
        return encoded(
            @{@"app" : browser.localizedName ?: @"",
              @"pid" : @(pid),
              @"title" : title,
              @"document" : url});
    }
}
static BOOL pidAlreadyEnhanced(pid_t pid) {
    static pid_t seen[32];
    static int next = 0;
    static os_unfair_lock lock = OS_UNFAIR_LOCK_INIT;
    os_unfair_lock_lock(&lock);
    for (int i = 0; i < 32; i++) {
        if (seen[i] == pid) {
            os_unfair_lock_unlock(&lock);
            return YES;
        }
        if (seen[i] > 0 && kill(seen[i], 0) != 0)
            seen[i] = 0;
    }
    int slot = -1;
    for (int i = 0; i < 32; i++) {
        if (seen[i] == 0) {
            slot = i;
            break;
        }
    }
    if (slot < 0) {
        slot = next;
        next = (next + 1) % 32;
    }
    seen[slot] = pid;
    os_unfair_lock_unlock(&lock);
    return NO;
}
static double rectIoU(CGRect a, CGRect b) {
    CGRect inter = CGRectIntersection(a, b);
    if (CGRectIsEmpty(inter)) return 0.0;
    double ia = CGRectGetWidth(inter) * CGRectGetHeight(inter);
    double ua = CGRectGetWidth(a) * CGRectGetHeight(a) + CGRectGetWidth(b) * CGRectGetHeight(b) - ia;
    return ua > 0.0 ? ia / ua : 0.0;
}
// The Rust caller has already identified a browser. An absent or ambiguous
// window must not be replaced with another window from the same process.
bool rd_window_private(int pid, double x, double y, double w, double h) {
    @autoreleasepool {
        if (!atomic_load(&incognitoShieldOn)) return false;
        if (!AXIsProcessTrusted() || pid <= 0) return true;
        AXUIElementRef app = AXUIElementCreateApplication(pid);
        if (!app) return true;
        AXUIElementSetMessagingTimeout(app, 0.08);
        id win = standardWindowForBounds(app, @{@"bounds" : box(CGRectMake(x, y, w, h))});
        bool blocked = browserWindowIsPrivate((__bridge AXUIElementRef)win);
        CFRelease(app);
        return blocked;
    }
}
char *rd_ax(int pid, double x, double y, double w, double h, const char *expectedPost) {
    @autoreleasepool {
        if (!AXIsProcessTrusted())
            return NULL;
        AXUIElementRef app = AXUIElementCreateApplication(pid);
        AXUIElementSetMessagingTimeout(app, 0.12);
        if (!pidAlreadyEnhanced(pid)) {
            AXUIElementSetAttributeValue(app, CFSTR("AXEnhancedUserInterface"), kCFBooleanTrue);
            AXUIElementSetAttributeValue(app, CFSTR("AXManualAccessibility"), kCFBooleanTrue);
            NSRunningApplication *owner = [NSRunningApplication runningApplicationWithProcessIdentifier:pid];
            NSString *bundle = owner.bundleIdentifier.lowercaseString;
            if ([bundle containsString:@"chrom"] || [bundle containsString:@"safari"] ||
                [bundle containsString:@"edge"] || [bundle containsString:@"brave"]) {
                for (int wait = 0; wait < 8; wait++) {
                    usleep(15000);
                    id probe = attribute(app, @"AXFocusedWindow");
                    if (probe && [attribute((__bridge AXUIElementRef)probe, @"AXChildren") count] > 0)
                        break;
                }
            }
        }
        id win = attribute(app, @"AXFocusedWindow") ?: attribute(app, @"AXMainWindow");
        CGRect bounds = CGRectMake(x, y, w, h);
        NSString *pinnedPost = expectedPost ? [NSString stringWithUTF8String:expectedPost] : nil;
        NSString *pinnedAnalytics = [pinnedPost stringByAppendingString:@"/analytics"];
        if (expectedPost) {
            CFRelease(app);
            if (!win)
                return NULL;
            AXUIElementRef window = (__bridge AXUIElementRef)win;
            if (![pinnedPost hasPrefix:@"https://x.com/"] || ![pinnedPost containsString:@"/status/"] ||
                ![documentAddress(window) isEqual:pinnedPost])
                return NULL;
            bounds = axBounds(window);
        } else {
            CGRect candidate = win ? axBounds((__bridge AXUIElementRef)win) : CGRectZero;
            BOOL exact = win && fabs(candidate.origin.x - x) <= 4 && fabs(candidate.origin.y - y) <= 4 &&
                         fabs(candidate.size.width - w) <= 4 && fabs(candidate.size.height - h) <= 4;
            if (!exact) {
                id bestWin = (win && rectIoU(candidate, bounds) >= 0.80) ? win : nil;
                double bestScore = bestWin ? rectIoU(candidate, bounds) : 0.0;
                NSArray *windows = attribute(app, @"AXWindows");
                win = nil;
                for (id v in windows) {
                    CGRect frame = axBounds((__bridge AXUIElementRef)v);
                    if (fabs(frame.origin.x - x) <= 4 && fabs(frame.origin.y - y) <= 4 &&
                        fabs(frame.size.width - w) <= 4 && fabs(frame.size.height - h) <= 4) {
                        win = v;
                        break;
                    }
                    double iou = rectIoU(frame, bounds);
                    if (iou > bestScore && iou >= 0.80) {
                        bestScore = iou;
                        bestWin = v;
                    }
                }
                if (!win)
                    win = bestWin;
            }
            CFRelease(app);
        }
        if (!win)
            return NULL;
        static NSSet *controls, *fields, *skipChildren, *containerRoles;
        static dispatch_once_t setsOnce;
        dispatch_once(&setsOnce, ^{
            controls = [NSSet setWithArray:@[
                @"AXButton", @"AXCheckBox", @"AXRadioButton", @"AXLink", @"AXMenuButton", @"AXMenuItem",
                @"AXPopUpButton", @"AXTab", @"AXDisclosureTriangle", @"AXIncrementor", @"AXSwitch", @"AXSlider",
                @"AXCell", @"AXRow", @"AXComboBox", @"AXTextField", @"AXTextArea", @"AXSearchField"
            ]];
            fields = [NSSet setWithArray:@[ @"AXComboBox", @"AXTextField", @"AXTextArea", @"AXSearchField" ]];
            skipChildren = [NSSet setWithArray:@[
                @"AXMenuBar", @"AXMenu", @"AXScrollBar", @"AXSplitter", @"AXGrowArea",
                @"AXRuler", @"AXMatte", @"AXStaticText", @"AXImage"
            ]];
            containerRoles = [NSSet setWithArray:@[
                @"AXWindow", @"AXWebArea", @"AXScrollArea", @"AXSplitGroup", @"AXTabGroup", @"AXSheet"
            ]];
        });
        CGRect cullBounds = CGRectInset(bounds, -40, -40);
        NSMutableArray *stack = [NSMutableArray arrayWithObject:win], *targets = [NSMutableArray new],
                       *spans = [NSMutableArray new];
        NSMutableArray *values = [NSMutableArray new];
        NSDictionary *document = nil;
        NSString *xURL = @"";
        NSUInteger documentDepth = 0;
        NSMutableArray *links = [NSMutableArray new], *pageText = [NSMutableArray new];
        NSMutableArray *postEngagement = [NSMutableArray new];
        NSUInteger engagementBudget = 0;
        BOOL draft = NO;
        int count = 0;
        BOOL secure = NO;
        BOOL changed = NO;
        CFAbsoluteTime start = CFAbsoluteTimeGetCurrent();
        while (stack.count > 0 && ++count <= 1800 && CFAbsoluteTimeGetCurrent() - start < .7) {
            id obj = stack.lastObject;
            [stack removeLastObject];
            NSArray *v = readAttributes((__bridge AXUIElementRef)obj);
            if (v.count < 11) {
                // A view may replace its children while the tree is being read.
                // Missing elements cannot prove that a control disappeared.
                changed = YES;
                continue;
            }
            NSString *role = validText(v[0]);
            BOOL password = [validText(v[1]) isEqualToString:@"AXSecureTextField"];
            if (password) {
                secure = YES;
                continue;
            }
            BOOL editable = [fields containsObject:role];
            CGRect r = boundsOf(v[5], v[6]);
            BOOL visible = CGRectIntersectsRect(bounds, r);
            NSString *valText = validText(v[4]);
            // Values are inspected locally for secrets and never enter the model index.
            if (editable && visible && valText.length) {
                [values addObject:valText];
            }
            NSString *label = validText(v[2]);
            if (!label.length)
                label = validText(v[3]);
            if (!label.length)
                label = validText(v[10]);
            if (!label.length && !editable)
                label = valText;
            if (!label.length)
                label = validText(v[9]);
            NSString *href = v.count > 11 && [v[11] isKindOfClass:NSURL.class]
                                 ? [v[11] absoluteString]
                                 : (v.count > 11 ? validText(v[11]) : @"");
            if (!document && [role isEqualToString:@"AXWebArea"] && visible) {
                document = box(r);
                documentDepth = stack.count;
                if ([href hasPrefix:@"https://x.com/i/grok"] ||
                    ([href hasPrefix:@"https://x.com/"] && [href containsString:@"/status/"]))
                    xURL = href;
            }
            if (xURL.length && stack.count >= documentDepth) {
                // The timestamp of the selected post links to its exact canonical URL.
                // The engagement group follows it, before Share and the reply timeline.
                if (pinnedPost && [role isEqual:@"AXLink"] &&
                    ([href isEqual:pinnedAnalytics] || ([href isEqual:pinnedPost] &&
                     [label containsString:@" · "] && [label containsString:@":"])))
                    engagementBudget = 32;
                if ([label isEqual:@"Share post"])
                    engagementBudget = 0;
                if (engagementBudget && postEngagement.count < 12) {
                    engagementBudget--;
                    for (id val in @[v[2], v[3], v[4]]) {
                        NSString *candidate = validText(val);
                        NSString *lower = candidate.lowercaseString;
                        if (([lower containsString:@" like"] || [lower containsString:@" repost"] ||
                             [lower containsString:@" view"]) && ![postEngagement containsObject:candidate])
                            [postEngagement addObject:candidate];
                    }
                }
                if ([role isEqual:@"AXLink"] && [href hasPrefix:@"https://x.com/"] &&
                    [href containsString:@"/status/"] && links.count < 60)
                    [links addObject:href];
                if (editable && ![role isEqual:@"AXSearchField"] && valText.length && visible)
                    draft = YES;
                if ([role isEqual:@"AXStaticText"] && label.length && pageText.count < 450)
                    [pageText addObject:label];
            }
            if ([controls containsObject:role] && visible &&
                !([v[7] isKindOfClass:NSNumber.class] && ![v[7] boolValue]) && (label.length || editable) &&
                targets.count < 240) {
                [targets addObject:@{
                    @"role" : role,
                    @"label" : label.length ? label : @"Text field",
                    @"rect" : box(r),
                    @"editable" : @(editable)
                }];
            } else if (label.length && spans.count < 800) {
                [spans addObject:@{@"text" : label, @"rect" : box(r)}];
            }
            if ([v[8] isKindOfClass:NSArray.class] && ![skipChildren containsObject:role]) {
                BOOL offscreenLeafGroup = !xURL.length && r.size.width > 0 && r.size.height > 0 &&
                                          ![containerRoles containsObject:role] &&
                                          !CGRectIntersectsRect(cullBounds, r);
                if (!offscreenLeafGroup) {
                    for (id child in [v[8] reverseObjectEnumerator]) {
                        if (stack.count < 2200)
                            [stack addObject:child];
                    }
                }
            }
        }
        return encoded(@{
            @"bounds":box(bounds),
            @"title" : validText(attribute((__bridge AXUIElementRef)win, @"AXTitle")),
            @"targets" : targets,
            @"document" : document ?: NSNull.null,
            @"x_page":@{@"url":xURL,@"links":links,@"text":pageText,@"draft":@(draft),
                        @"post_engagement":postEngagement},
            @"spans" : spans,
            @"values" : values,
            @"secure" : @(secure),
            @"changed" : @(changed),
            @"partial" : (stack.count || targets.count >= 240 || spans.count >= 800) ? @YES : @NO
        });
    }
}

// One application window, screen pixels only. A new task cannot inherit an old frame.
// A short inactivity deadline also releases streams created by one-shot inspections.
@interface RDWindowStream : NSObject <SCStreamOutput, SCStreamDelegate>
@property(nonatomic, strong) NSCondition *lock;
@property(nonatomic, strong) SCStream *stream;
@property(nonatomic, strong) id latest;
@property(nonatomic, assign) CGWindowID windowID;
@property(nonatomic, assign) size_t width;
@property(nonatomic, assign) size_t height;
@property(nonatomic, assign) BOOL stopped;
@property(nonatomic, assign) double refreshed;
@property(nonatomic, assign) unsigned long long ticket;
@end

@implementation RDWindowStream
- (instancetype)init {
    self = [super init];
    if (self)
        _lock = [NSCondition new];
    return self;
}
- (void)stream:(SCStream *)stream
    didOutputSampleBuffer:(CMSampleBufferRef)sample
                   ofType:(SCStreamOutputType)type {
    if (type != SCStreamOutputTypeScreen || !CMSampleBufferIsValid(sample))
        return;
    NSArray *info = (__bridge NSArray *)CMSampleBufferGetSampleAttachmentsArray(sample, false);
    NSNumber *value = info.firstObject[SCStreamFrameInfoStatus];
    if (!value)
        return;
    SCFrameStatus status = value.integerValue;
    [self.lock lock];
    if (!self.stopped) {
        if (status == SCFrameStatusComplete || status == SCFrameStatusStarted) {
            CVImageBufferRef frame = CMSampleBufferGetImageBuffer(sample);
            if (frame && CVPixelBufferGetWidth(frame) == self.width &&
                CVPixelBufferGetHeight(frame) == self.height) {
                self.latest = (__bridge id)frame;
                self.refreshed = NSProcessInfo.processInfo.systemUptime;
            }
        } else if (status == SCFrameStatusIdle) {
            if (self.latest)
                self.refreshed = NSProcessInfo.processInfo.systemUptime;
        } else {
            self.latest = nil;
        }
        [self.lock broadcast];
    }
    [self.lock unlock];
}
- (void)stream:(SCStream *)stream didStopWithError:(NSError *)error {
    [self.lock lock];
    self.stopped = YES;
    self.latest = nil;
    [self.lock broadcast];
    [self.lock unlock];
}
- (void)end {
    [self.lock lock];
    if (self.stopped) {
        [self.lock unlock];
        return;
    }
    self.stopped = YES;
    self.latest = nil;
    [self.lock broadcast];
    [self.lock unlock];
    [self.stream stopCaptureWithCompletionHandler:nil];
}
- (id)frame {
    [self.lock lock];
    if (!self.latest) {
        NSDate *deadline = [NSDate dateWithTimeIntervalSinceNow:.48];
        while (!self.stopped && !self.latest) {
            if (![self.lock waitUntilDate:deadline]) {
                [self.lock unlock];
                return nil;
            }
        }
    } else if (!self.stopped && NSProcessInfo.processInfo.systemUptime - self.refreshed > .25) {
        // Static windows stop emitting SCFrameStatusComplete frames. Wait briefly
        // for a fresh frame, then keep the valid latest buffer instead of tearing
        // down the stream and paying a cold fallback capture.
        NSDate *deadline = [NSDate dateWithTimeIntervalSinceNow:.016];
        [self.lock waitUntilDate:deadline];
    }
    id held = self.stopped ? nil : self.latest;
    [self.lock unlock];
    if (!held)
        return nil;
    CGImageRef cg = NULL;
    OSStatus status = VTCreateCGImageFromCVPixelBuffer((__bridge CVPixelBufferRef)held, NULL, &cg);
    if (status != noErr || !cg)
        return nil;
    return CFBridgingRelease(cg);
}
@end
static RDWindowStream *feed = nil;
static SCContentFilter *liveFilter API_AVAILABLE(macos(14.0)) = nil;
static CGDirectDisplayID liveFilterDisplay = 0;
static CFAbsoluteTime liveFilterStamp = 0;
static NSString *const liveFilterLock = @"RDLiveFilterLock";
void rd_release_capture(void) {
    @autoreleasepool {
        RDWindowStream *old = nil;
        @synchronized(RDWindowStream.class) {
            old = feed;
            feed = nil;
        }
        [old end];
        if (@available(macOS 14.0, *)) {
            @synchronized(liveFilterLock) {
                liveFilter = nil;
                liveFilterDisplay = 0;
                liveFilterStamp = 0;
            }
        }
    }
}
static id windowFrame(CGWindowID wid, SCContentFilter *filter, SCStreamConfiguration *config) {
    static dispatch_queue_t screenQueue;
    static dispatch_once_t queueOnce;
    dispatch_once(&queueOnce, ^{
        screenQueue = dispatch_queue_create("app.reflexdesk.screen", DISPATCH_QUEUE_SERIAL);
    });
    RDWindowStream *current = nil;
    @synchronized(RDWindowStream.class) {
        if (feed && (feed.windowID != wid || feed.width != config.width || feed.height != config.height)) {
            [feed end];
            feed = nil;
        }
        if (!feed) {
            RDWindowStream *candidate = [RDWindowStream new];
            candidate.windowID = wid;
            candidate.width = config.width;
            candidate.height = config.height;
            config.capturesAudio = NO;
            config.pixelFormat = kCVPixelFormatType_32BGRA;
            config.minimumFrameInterval = CMTimeMake(1, 30);
            config.queueDepth = 3;
            candidate.stream = [[SCStream alloc] initWithFilter:filter
                                                  configuration:config
                                                       delegate:candidate];
            if (![candidate.stream addStreamOutput:candidate
                                              type:SCStreamOutputTypeScreen
                                sampleHandlerQueue:screenQueue
                                             error:nil])
                return nil;
            [candidate.stream startCaptureWithCompletionHandler:^(NSError *error) {
              if (error)
                  [candidate stream:candidate.stream didStopWithError:error];
            }];
            feed = candidate;
        }
        current = feed;
        unsigned long long tag = ++current.ticket;
        __weak RDWindowStream *weak = current;
        dispatch_after(dispatch_time(DISPATCH_TIME_NOW, 12000 * NSEC_PER_MSEC),
                       dispatch_get_global_queue(QOS_CLASS_UTILITY, 0), ^{
                         RDWindowStream *old = weak;
                         if (!old)
                             return;
                         @synchronized(RDWindowStream.class) {
                             if (feed == old && old.ticket == tag) {
                                 feed = nil;
                                 [old end];
                             }
                         }
                       });
    }
    id result = [current frame];
    if (!result)
        rd_release_capture();
    return result;
}

static SCWindow *findWindow(CGWindowID wid) API_AVAILABLE(macos(14.0)) {
    static SCWindow *cached;
    static CFAbsoluteTime stamp;
    @synchronized(SCWindow.class) {
        if (cached.windowID == wid && CFAbsoluteTimeGetCurrent() - stamp < 2.)
            return cached;
        dispatch_semaphore_t ready = dispatch_semaphore_create(0);
        __block SCWindow *found = nil;
        [SCShareableContent
            getShareableContentExcludingDesktopWindows:YES
                                   onScreenWindowsOnly:YES
                                     completionHandler:^(SCShareableContent *c, NSError *err) {
                                       (void)err;
                                       for (SCWindow *win in c.windows) {
                                           if (win.windowID == wid &&
                                               win.owningApplication.processID != getpid()) {
                                               found = win;
                                               break;
                                           }
                                       }
                                       dispatch_semaphore_signal(ready);
                                     }];
        if (dispatch_semaphore_wait(ready, dispatch_time(DISPATCH_TIME_NOW, 1600 * NSEC_PER_MSEC)))
            return nil;
        cached = found;
        stamp = CFAbsoluteTimeGetCurrent();
        return cached;
    }
}
static NSString *cgImageDigest(CGImageRef image) {
    CFDataRef raw = CGDataProviderCopyData(CGImageGetDataProvider(image));
    if (!raw) return @"";
    unsigned char hash[CC_SHA256_DIGEST_LENGTH];
    CC_SHA256(CFDataGetBytePtr(raw), (CC_LONG)MIN(CFDataGetLength(raw), (CFIndex)(16 * 1024 * 1024)), hash);
    CFRelease(raw);
    char hex[CC_SHA256_DIGEST_LENGTH * 2 + 1];
    static const char digits[] = "0123456789abcdef";
    for (int i = 0; i < CC_SHA256_DIGEST_LENGTH; i++) {
        hex[i * 2] = digits[hash[i] >> 4];
        hex[i * 2 + 1] = digits[hash[i] & 0x0f];
    }
    hex[CC_SHA256_DIGEST_LENGTH * 2] = 0;
    return [NSString stringWithUTF8String:hex];
}
char *rd_capture(unsigned int wid, double x, double y, double w, double h, bool ocr, bool needJpeg) {
    @autoreleasepool {
        BOOL active = NO;
        @synchronized(RDWindowStream.class) {
            active = feed && feed.windowID == wid;
        }
        if (!active && !CGPreflightScreenCaptureAccess())
            return NULL;
        if (@available(macOS 14.0, *)) {
            SCWindow *window = findWindow(wid);
            if (!window)
                return NULL;
            SCContentFilter *filter = [[SCContentFilter alloc] initWithDesktopIndependentWindow:window];
            SCStreamConfiguration *config = [SCStreamConfiguration new];
            double scale = MIN(1., (ocr ? 1560. : 940.) / MAX(w, h));
            config.width = (size_t)round(w * scale);
            config.height = (size_t)round(h * scale);
            config.showsCursor = NO;
            config.ignoreShadowsSingleWindow = YES;
            config.scalesToFit = YES;
            if (@available(macOS 14.2, *)) {
                config.includeChildWindows = NO;
            }
            __block id owner = ocr ? nil : windowFrame(wid, filter, config);
            if (!owner) {
                dispatch_semaphore_t ready = dispatch_semaphore_create(0);
                [SCScreenshotManager captureImageWithFilter:filter
                                              configuration:config
                                          completionHandler:^(CGImageRef image, NSError *error) {
                                            (void)error;
                                            if (image)
                                                owner = (__bridge id)image;
                                            dispatch_semaphore_signal(ready);
                                          }];
                if (dispatch_semaphore_wait(ready, dispatch_time(DISPATCH_TIME_NOW, 2 * NSEC_PER_SEC)) ||
                    !owner)
                    return NULL;
            }
            CGImageRef image = (__bridge CGImageRef)owner;
            NSMutableArray *words = [NSMutableArray new];
            if (ocr) {
                VNRecognizeTextRequest *req = [VNRecognizeTextRequest new];
                req.recognitionLevel = VNRequestTextRecognitionLevelFast;
                req.usesLanguageCorrection = NO;
                VNImageRequestHandler *handler = [[VNImageRequestHandler alloc] initWithCGImage:image
                                                                                        options:@{}];
                if ([handler performRequests:@[ req ] error:nil]) {
                    for (VNRecognizedTextObservation *v in req.results) {
                        VNRecognizedText *text = [v topCandidates:1].firstObject;
                        if (!text.string.length || text.confidence < .24)
                            continue;
                        CGRect b = v.boundingBox;
                        CGRect r = CGRectMake(x + b.origin.x * w, y + (1 - CGRectGetMaxY(b)) * h,
                                              b.size.width * w, b.size.height * h);
                        [words addObject:@{@"role" : @"ocr", @"label" : text.string, @"rect" : box(r)}];
                    }
                }
            }
            if (!needJpeg) {
                return encoded(@{@"jpeg" : @"", @"digest" : cgImageDigest(image), @"words" : words});
            }
            NSMutableData *data = [NSMutableData new];
            CGImageDestinationRef dest = CGImageDestinationCreateWithData((__bridge CFMutableDataRef)data,
                                                                          CFSTR("public.jpeg"), 1, NULL);
            if (!dest)
                return NULL;
            CGImageDestinationAddImage(
                dest, image,
                (__bridge CFDictionaryRef)
                    @{(id)kCGImageDestinationLossyCompressionQuality : @.62});
            BOOL ok = CGImageDestinationFinalize(dest);
            CFRelease(dest);
            if (!ok)
                return NULL;
            return encoded(@{@"jpeg" : [data base64EncodedStringWithOptions:0], @"digest" : @"", @"words" : words});
        }
        return NULL;
    }
}

static bool elementIsSecure(AXUIElementRef el) {
    if (!el) return false;
    NSString *subrole = validText(attribute(el, @"AXSubrole"));
    if ([subrole isEqualToString:@"AXSecureTextField"]) return true;
    NSString *role = validText(attribute(el, @"AXRole"));
    if ([role isEqualToString:@"AXSecureTextField"]) return true;
    return false;
}

bool rd_focused_secure(void) {
    @autoreleasepool {
        NSRunningApplication *front = NSWorkspace.sharedWorkspace.frontmostApplication;
        NSString *bundle = front.bundleIdentifier.lowercaseString ?: @"";
        if ([bundle isEqualToString:@"com.apple.securityagent"] ||
            [bundle isEqualToString:@"com.apple.passwords"] ||
            [bundle isEqualToString:@"com.apple.keychainaccess"]) {
            return true;
        }
        if (!AXIsProcessTrusted()) return false;
        AXUIElementRef sys = AXUIElementCreateSystemWide();
        if (sys) {
            AXUIElementSetMessagingTimeout(sys, 0.05);
            id focused = attribute(sys, @"AXFocusedUIElement");
            CFRelease(sys);
            if (focused && elementIsSecure((__bridge AXUIElementRef)focused)) return true;
        }
        pid_t pid = front.processIdentifier;
        if (pid == getpid()) pid = atomic_load(&lastExternalApp);
        if (pid > 0 && pid != getpid()) {
            AXUIElementRef app = AXUIElementCreateApplication(pid);
            if (app) {
                AXUIElementSetMessagingTimeout(app, 0.05);
                id focused = attribute(app, @"AXFocusedUIElement");
                CFRelease(app);
                if (focused && elementIsSecure((__bridge AXUIElementRef)focused)) return true;
            }
        }
        return false;
    }
}

char *rd_live_display_context(void) {
    @autoreleasepool {
        CGDirectDisplayID targetDisplay = 0;
        NSDictionary *front = top();
        if (front) {
            NSDictionary *b = front[@"bounds"];
            CGRect r = CGRectMake([b[@"x"] doubleValue], [b[@"y"] doubleValue],
                                  [b[@"w"] doubleValue], [b[@"h"] doubleValue]);
            targetDisplay = displayForRect(r);
        }
        if (!targetDisplay) {
            __block CGDirectDisplayID widgetDisp = 0;
            onMain(^{ widgetDisp = screenID(hoverWidget.screen); });
            targetDisplay = widgetDisp;
        }
        if (!targetDisplay || !CGDisplayIsActive(targetDisplay)) {
            targetDisplay = CGMainDisplayID();
        }
        CGRect dbounds = CGDisplayBounds(targetDisplay);
        NSMutableArray *windows = [NSMutableArray new];
        for (NSDictionary *d in visibleWindows()) {
            pid_t pid = [d[(id)kCGWindowOwnerPID] intValue];
            if (pid == getpid()) continue;
            if ([d[(id)kCGWindowAlpha] doubleValue] < 0.05) continue;
            if ([d[(id)kCGWindowLayer] intValue] < 0) continue;
            CGRect r = windowRect(d);
            if (r.size.width < 20 || r.size.height < 20) continue;
            if (!CGRectIntersectsRect(r, dbounds)) continue;
            NSString *owner = d[(id)kCGWindowOwnerName] ?: @"";
            if ([@[ @"Dock", @"Window Server", @"WindowManager", @"Control Center" ] containsObject:owner])
                continue;
            [windows addObject:@{
                @"id" : d[(id)kCGWindowNumber] ?: @0,
                @"pid" : @(pid),
                @"app" : owner,
                @"title" : d[(id)kCGWindowName] ?: @"",
                @"bounds" : box(r)
            }];
        }
        return encoded(@{
            @"display_id" : @(targetDisplay),
            @"bounds" : box(dbounds),
            @"windows" : windows
        });
    }
}

static NSData *encodeJpegQuality(CGImageRef image, double quality) {
    NSMutableData *data = [NSMutableData new];
    CGImageDestinationRef dest = CGImageDestinationCreateWithData(
        (__bridge CFMutableDataRef)data, CFSTR("public.jpeg"), 1, NULL);
    if (!dest) return nil;
    CGImageDestinationAddImage(
        dest, image,
        (__bridge CFDictionaryRef)@{(id)kCGImageDestinationLossyCompressionQuality : @(quality)});
    BOOL ok = CGImageDestinationFinalize(dest);
    CFRelease(dest);
    return ok ? data : nil;
}

static CGImageRef scaleCGImage(CGImageRef image, size_t width, size_t height) {
    if (!image || width < 2 || height < 2) return NULL;
    CGColorSpaceRef cs = CGColorSpaceCreateDeviceRGB();
    if (!cs) return NULL;
    CGContextRef ctx = CGBitmapContextCreate(
        NULL, width, height, 8, 0, cs, kCGBitmapByteOrder32Little | kCGImageAlphaPremultipliedFirst);
    CGColorSpaceRelease(cs);
    if (!ctx) return NULL;
    CGContextSetInterpolationQuality(ctx, kCGInterpolationMedium);
    CGContextDrawImage(ctx, CGRectMake(0, 0, (CGFloat)width, (CGFloat)height), image);
    CGImageRef scaled = CGBitmapContextCreateImage(ctx);
    CGContextRelease(ctx);
    return scaled;
}

static NSData *encodeJpegWithinBudget(CGImageRef image, size_t maxBytes) {
    static const double qualities[] = {0.76, 0.64, 0.52, 0.40, 0.30, 0.22};
    for (size_t i = 0; i < sizeof(qualities) / sizeof(qualities[0]); i++) {
        NSData *data = encodeJpegQuality(image, qualities[i]);
        if (data && (maxBytes == 0 || data.length <= maxBytes)) return data;
    }
    if (maxBytes == 0) return nil;
    CGImageRef current = CGImageRetain(image);
    static const double lowQualities[] = {0.45, 0.32, 0.22, 0.15};
    for (int pass = 0; pass < 2; pass++) {
        size_t w = MAX((size_t)2, (size_t)llround((double)CGImageGetWidth(current) * 0.75) & ~(size_t)1);
        size_t h = MAX((size_t)2, (size_t)llround((double)CGImageGetHeight(current) * 0.75) & ~(size_t)1);
        CGImageRef next = scaleCGImage(current, w, h);
        CGImageRelease(current);
        if (!next) return nil;
        current = next;
        for (size_t i = 0; i < sizeof(lowQualities) / sizeof(lowQualities[0]); i++) {
            NSData *data = encodeJpegQuality(current, lowQualities[i]);
            if (data && data.length <= maxBytes) {
                CGImageRelease(current);
                return data;
            }
        }
    }
    CGImageRelease(current);
    return nil;
}

static SCContentFilter *liveDisplayFilter(CGDirectDisplayID requestedDisplay, CGDirectDisplayID *resolvedOut)
    API_AVAILABLE(macos(14.0)) {
    CGDirectDisplayID targetId = requestedDisplay ? requestedDisplay : CGMainDisplayID();
    @synchronized(liveFilterLock) {
        if (liveFilter && liveFilterDisplay == targetId &&
            CFAbsoluteTimeGetCurrent() - liveFilterStamp < 3.0) {
            if (resolvedOut) *resolvedOut = liveFilterDisplay;
            return liveFilter;
        }
    }
    dispatch_semaphore_t ready = dispatch_semaphore_create(0);
    __block SCContentFilter *built = nil;
    __block CGDirectDisplayID foundId = 0;
    pid_t selfPid = getpid();
    [SCShareableContent
        getShareableContentExcludingDesktopWindows:NO
                               onScreenWindowsOnly:YES
                                 completionHandler:^(SCShareableContent *c, NSError *err) {
                                     (void)err;
                                     if (c && c.displays.count) {
                                         SCDisplay *display = nil;
                                         for (SCDisplay *cand in c.displays) {
                                             if (cand.displayID == targetId) {
                                                 display = cand;
                                                 break;
                                             }
                                         }
                                         if (!display) display = c.displays.firstObject;
                                         if (display) {
                                             foundId = display.displayID;
                                             SCRunningApplication *selfApp = nil;
                                             for (SCRunningApplication *app in c.applications) {
                                                 if (app.processID == selfPid) {
                                                     selfApp = app;
                                                     break;
                                                 }
                                             }
                                             if (selfApp) {
                                                 built = [[SCContentFilter alloc]
                                                     initWithDisplay:display
                                               excludingApplications:@[ selfApp ]
                                                    exceptingWindows:@[]];
                                             } else {
                                                 NSMutableArray<SCWindow *> *excluded = [NSMutableArray new];
                                                 for (SCWindow *win in c.windows) {
                                                     if (win.owningApplication.processID == selfPid) {
                                                         [excluded addObject:win];
                                                     }
                                                 }
                                                 built = [[SCContentFilter alloc]
                                                      initWithDisplay:display
                                                     excludingWindows:excluded];
                                             }
                                         }
                                     }
                                     dispatch_semaphore_signal(ready);
                                 }];
    if (dispatch_semaphore_wait(ready, dispatch_time(DISPATCH_TIME_NOW, 1600 * NSEC_PER_MSEC)) || !built)
        return nil;
    @synchronized(liveFilterLock) {
        liveFilter = built;
        liveFilterDisplay = foundId;
        liveFilterStamp = CFAbsoluteTimeGetCurrent();
    }
    if (resolvedOut) *resolvedOut = foundId;
    return built;
}

char *rd_capture_live(uint32_t displayId, uint32_t maxEdge, size_t maxBytes) {
    @autoreleasepool {
        if (!CGPreflightScreenCaptureAccess()) return NULL;
        if (@available(macOS 14.0, *)) {
            CGDirectDisplayID resolved = 0;
            SCContentFilter *filter = liveDisplayFilter(displayId, &resolved);
            if (!filter || !resolved) return NULL;
            CGRect dbounds = CGDisplayBounds(resolved);
            double dw = dbounds.size.width > 0 ? dbounds.size.width : 1280.0;
            double dh = dbounds.size.height > 0 ? dbounds.size.height : 720.0;
            double cap = maxEdge > 0 ? (double)maxEdge : 1280.0;
            double longest = MAX(dw, dh);
            double scale = longest > cap ? (cap / longest) : 1.0;
            size_t outW = MAX((size_t)2, (size_t)llround(dw * scale) & ~(size_t)1);
            size_t outH = MAX((size_t)2, (size_t)llround(dh * scale) & ~(size_t)1);
            SCStreamConfiguration *config = [SCStreamConfiguration new];
            config.width = outW;
            config.height = outH;
            config.showsCursor = YES;
            config.scalesToFit = YES;
            config.capturesAudio = NO;
            dispatch_semaphore_t ready = dispatch_semaphore_create(0);
            __block id owner = nil;
            [SCScreenshotManager
                captureImageWithFilter:filter
                         configuration:config
                     completionHandler:^(CGImageRef image, NSError *error) {
                         (void)error;
                         if (image) owner = (__bridge id)image;
                         dispatch_semaphore_signal(ready);
                     }];
            if (dispatch_semaphore_wait(ready, dispatch_time(DISPATCH_TIME_NOW, 1500 * NSEC_PER_MSEC)) ||
                !owner) {
                @synchronized(liveFilterLock) {
                    liveFilter = nil;
                    liveFilterDisplay = 0;
                    liveFilterStamp = 0;
                }
                return NULL;
            }
            CGImageRef image = (__bridge CGImageRef)owner;
            NSData *jpeg = encodeJpegWithinBudget(image, maxBytes);
            if (!jpeg) return NULL;
            return encoded(@{
                @"jpeg" : [jpeg base64EncodedStringWithOptions:0],
                @"bounds" : box(dbounds)
            });
        }
        return NULL;
    }
}

static const int64_t rdTag = 0x52444658;
static CFMachPortRef eventTap;
static _Atomic bool listening = false;
static void (*inputHandler)(bool);
static CGEventRef receive(CGEventTapProxy proxy, CGEventType type, CGEventRef event, void *context) {
    (void)proxy;
    (void)context;
    if (type == kCGEventTapDisabledByTimeout || type == kCGEventTapDisabledByUserInput) {
        atomic_store(&listening, false);
        inputHandler(false);
        if (eventTap) {
            CGEventTapEnable(eventTap, true);
            atomic_store(&listening, CGEventTapIsEnabled(eventTap));
        }
        return event;
    }
    if (CGEventGetIntegerValueField(event, kCGEventSourceUserData) == rdTag)
        return event;
    bool esc = type == kCGEventKeyDown && CGEventGetIntegerValueField(event, kCGKeyboardEventKeycode) == 53;
    if (esc && CGEventGetIntegerValueField(event, kCGKeyboardEventAutorepeat))
        return event;
    inputHandler(esc);
    return event;
}
void rd_listen(void (*callback)(bool)) {
    @autoreleasepool {
        // A background readiness check must not initiate an OS permission
        // request. Only a user pressing the setup shortcut should do that.
        if (!AXIsProcessTrusted() && !CGPreflightListenEventAccess())
            return;
        inputHandler = callback;
        CGEventMask mask = CGEventMaskBit(kCGEventMouseMoved) | CGEventMaskBit(kCGEventKeyDown) |
                           CGEventMaskBit(kCGEventLeftMouseDown) | CGEventMaskBit(kCGEventRightMouseDown) |
                           CGEventMaskBit(kCGEventLeftMouseDragged) | CGEventMaskBit(kCGEventOtherMouseDown) |
                           CGEventMaskBit(kCGEventScrollWheel) | CGEventMaskBit(kCGEventFlagsChanged);
        eventTap = CGEventTapCreate(kCGSessionEventTap, kCGHeadInsertEventTap, kCGEventTapOptionListenOnly,
                                    mask, receive, NULL);
        if (!eventTap)
            return;
        CFRunLoopSourceRef source = CFMachPortCreateRunLoopSource(NULL, eventTap, 0);
        if (source) {
            CFRunLoopRef loop = CFRunLoopGetCurrent();
            CFRunLoopAddSource(loop, source, kCFRunLoopCommonModes);
            CGEventTapEnable(eventTap, true);
            atomic_store(&listening, CGEventTapIsEnabled(eventTap));
            // A port invalidated across sleep or a permissions change may never
            // receive the disabled callback. Let the shell attach a fresh tap.
            while (atomic_load(&listening) && CFMachPortIsValid(eventTap) && CGEventTapIsEnabled(eventTap)) {
                @autoreleasepool {
                    SInt32 reason = CFRunLoopRunInMode(kCFRunLoopDefaultMode, 0.5, false);
                    if (reason == kCFRunLoopRunFinished || reason == kCFRunLoopRunStopped)
                        break;
                }
            }
            if (atomic_exchange(&listening, false))
                inputHandler(false);
            CFRunLoopRemoveSource(loop, source, kCFRunLoopCommonModes);
            CFRelease(source);
        }
        CFMachPortInvalidate(eventTap);
        CFRelease(eventTap);
        eventTap = NULL;
    }
}
bool rd_listening(void) { return atomic_load(&listening); }
bool rd_drive_ready(void) { return rd_listening() && AXIsProcessTrusted(); }
int rd_permissions(void) {
    @autoreleasepool {
        bool active = rd_listening();
        return (CGPreflightScreenCaptureAccess() ? 1 : 0) | (AXIsProcessTrusted() ? 2 : 0) |
               (active ? 4 : 0) | ((active || CGPreflightListenEventAccess()) ? 16 : 0) |
               ([AVCaptureDevice authorizationStatusForMediaType:AVMediaTypeAudio] ==
                        AVAuthorizationStatusAuthorized
                    ? 8
                    : 0) |
               ([AVCaptureDevice authorizationStatusForMediaType:AVMediaTypeVideo] ==
                        AVAuthorizationStatusAuthorized
                    ? 32
                    : 0);
    }
}
// Returns 0=not_determined, 1=restricted, 2=denied, 3=authorized.
int rd_media_auth_status(int kind) {
    @autoreleasepool {
        AVMediaType mediaType = nil;
        if (kind == 4) {
            mediaType = AVMediaTypeAudio;
        } else if (kind == 5) {
            mediaType = AVMediaTypeVideo;
        } else {
            return 0;
        }
        switch ([AVCaptureDevice authorizationStatusForMediaType:mediaType]) {
            case AVAuthorizationStatusNotDetermined: return 0;
            case AVAuthorizationStatusRestricted: return 1;
            case AVAuthorizationStatusDenied: return 2;
            case AVAuthorizationStatusAuthorized: return 3;
        }
        return 0;
    }
}
// Triggers the native macOS permission request for the given kind.
// Returns true ONLY when an in-app macOS prompt was shown (Microphone/Camera in
// AVAuthorizationStatusNotDetermined) so the caller does not steal focus by
// opening System Settings on top of the dialog. Returns false when the caller
// should open the corresponding System Settings Privacy pane directly.
bool rd_request(int kind) {
    @autoreleasepool {
        if (kind == 1) {
            if (!CGPreflightScreenCaptureAccess()) {
                onMain(^{
                    CGRequestScreenCaptureAccess();
                });
            }
            return false;
        }
        if (kind == 2) {
            if (!AXIsProcessTrusted()) {
                onMain(^{
                    AXIsProcessTrustedWithOptions((__bridge CFDictionaryRef)
                                                      @{(__bridge NSString *)kAXTrustedCheckOptionPrompt : @YES});
                });
            }
            return false;
        }
        if (kind == 3) {
            if (!CGPreflightListenEventAccess()) {
                onMain(^{
                    CGRequestListenEventAccess();
                });
            }
            return false;
        }
        if (kind == 4 || kind == 5) {
            AVMediaType mediaType = (kind == 4) ? AVMediaTypeAudio : AVMediaTypeVideo;
            AVAuthorizationStatus status = [AVCaptureDevice authorizationStatusForMediaType:mediaType];
            if (status == AVAuthorizationStatusNotDetermined) {
                dispatch_async(dispatch_get_main_queue(), ^{
                    [NSRunningApplication.currentApplication activateWithOptions:0];
                    [AVCaptureDevice requestAccessForMediaType:mediaType
                                             completionHandler:^(BOOL ok) {
                                               (void)ok;
                                             }];
                });
                return true;
            }
            return false;
        }
        return false;
    }
}
bool rd_open_permissions_pane(const char *section) {
    @autoreleasepool {
        if (!section || !section[0]) return false;
        NSString *anchor = [NSString stringWithUTF8String:section];
        if (!anchor.length) return false;
        NSString *urlStr = [NSString
            stringWithFormat:@"x-apple.systempreferences:com.apple.preference.security?Privacy_%@", anchor];
        NSURL *target = [NSURL URLWithString:urlStr];
        if (!target) return false;
        __block BOOL opened = NO;
        onMain(^{
            opened = [NSWorkspace.sharedWorkspace openURL:target];
            if (opened) {
                for (NSRunningApplication *app in [NSRunningApplication
                         runningApplicationsWithBundleIdentifier:@"com.apple.systempreferences"]) {
                    [app unhide];
                    [app activateWithOptions:0];
                    break;
                }
            }
        });
        return opened;
    }
}
bool rd_reveal_path(const char *path) {
    @autoreleasepool {
        if (!path || !path[0]) return false;
        NSString *filePath = [NSString stringWithUTF8String:path];
        if (!filePath.length || ![NSFileManager.defaultManager fileExistsAtPath:filePath])
            return false;
        NSURL *url = [NSURL fileURLWithPath:filePath];
        if (!url) return false;
        onMain(^{
            [NSWorkspace.sharedWorkspace activateFileViewerSelectingURLs:@[ url ]];
        });
        return true;
    }
}
bool rd_focus(int pid, unsigned int wid) {
    @autoreleasepool {
        if ([top()[@"id"] unsignedIntValue] != wid)
            return false;
        NSRunningApplication *front = NSWorkspace.sharedWorkspace.frontmostApplication;
        if (front.processIdentifier == pid)
            return true;
        if (front.processIdentifier != getpid())
            return false;
        NSRunningApplication *target = [NSRunningApplication runningApplicationWithProcessIdentifier:pid];
        if (!target || ![target activateWithOptions:0])
            return false;
        for (int i = 0; i < 60; i++) {
            if (NSWorkspace.sharedWorkspace.frontmostApplication.processIdentifier == pid)
                return true;
            usleep(4000);
        }
        return false;
    }
}
static bool systemPlane(NSDictionary *info, CGPoint point) {
    int layer = [info[(id)kCGWindowLayer] intValue];
    if (layer != 20 && layer != 21 && layer != 23 && layer != 24)
        return false;
    CGDirectDisplayID display = 0;
    uint32_t count = 0;
    if (CGGetDisplaysWithPoint(point, 1, &display, &count) != kCGErrorSuccess || count != 1)
        return false;
    pid_t owner = [info[(id)kCGWindowOwnerPID] intValue];
    NSRunningApplication *app = [NSRunningApplication runningApplicationWithProcessIdentifier:owner];
    return requiresSystemHitTest(layer, windowRect(info), CGDisplayBounds(display),
                                 app.bundleIdentifier, app.bundleURL.path);
}

// While the pointer rests on the last target, Quartz may list its sprite as a
// window above every app. Require the system executable and the cursor layer.
// The hit still needs independent confirmation from Accessibility and AppKit.
static bool systemCursor(NSDictionary *info) {
    if ([info[(id)kCGWindowLayer] intValue] != CGWindowLevelForKey(kCGCursorWindowLevelKey) ||
        ![info[(id)kCGWindowOwnerName] isEqual:@"Window Server"])
        return false;
    pid_t owner = [info[(id)kCGWindowOwnerPID] intValue];
    if (owner <= 0)
        return false;
    static _Atomic pid_t cachedWsPid = 0;
    if (atomic_load(&cachedWsPid) == owner)
        return true;
    char path[PROC_PIDPATHINFO_MAXSIZE] = {0};
    if (proc_pidpath(owner, path, sizeof(path)) <= 0)
        return false;
    NSString *executable = [NSString stringWithUTF8String:path];
    bool ok = [executable hasPrefix:@"/System/Library/"] &&
              [executable.lastPathComponent isEqual:@"WindowServer"];
    if (ok)
        atomic_store(&cachedWsPid, owner);
    return ok;
}

// Quartz uses top-left coordinates. AppKit uses the lower-left corner of
// the primary screen, including for points on a secondary display.
static bool pointReaches(int pid, unsigned int window, CGPoint point) {
    AXUIElementRef system = AXUIElementCreateSystemWide();
    if (!system)
        return false;
    AXUIElementSetMessagingTimeout(system, .08);
    AXUIElementRef target = NULL;
    AXError status = AXUIElementCopyElementAtPosition(system, point.x, point.y, &target);
    CFRelease(system);
    if (status != kAXErrorSuccess || !target)
        return false;
    pid_t owner = -1;
    AXError result = AXUIElementGetPid(target, &owner);
    CFRelease(target);
    if (result != kAXErrorSuccess || owner != pid)
        return false;
    __block BOOL exact = NO;
    void (^check)(void) = ^{
        (void)[NSApplication sharedApplication];
        NSPoint p = NSMakePoint(point.x, CGRectGetMaxY(CGDisplayBounds(CGMainDisplayID())) - point.y);
        exact = [NSWindow windowNumberAtPoint:p belowWindowWithWindowNumber:0] == window;
    };
    if (NSThread.isMainThread)
        check();
    else
        dispatch_sync(dispatch_get_main_queue(), check);
    return exact && NSWorkspace.sharedWorkspace.frontmostApplication.processIdentifier == pid;
}
static bool floatingPanelNeedsProof(int layer, pid_t owner, pid_t target) {
    return layer == NSFloatingWindowLevel && owner > 0 && owner != getpid() && owner != target;
}

int rd_hit(int pid, unsigned int wid, double x, double y) {
    @autoreleasepool {
        if (!atomic_load(&listening))
            return 1;
        if (NSWorkspace.sharedWorkspace.frontmostApplication.processIdentifier != pid)
            return 2;
        CGPoint p = CGPointMake(x, y);
        bool verifyPoint = false;
        for (NSDictionary *d in visibleWindows()) {
            if ([d[(id)kCGWindowAlpha] doubleValue] < .05 || !CGRectContainsPoint(windowRect(d), p))
                continue;
            if ([d[(id)kCGWindowNumber] unsignedIntValue] == wid &&
                [d[(id)kCGWindowOwnerPID] intValue] == pid)
                return verifyPoint && !pointReaches(pid, wid, p) ? 7 : 0;
            // A separate floating panel can ignore mouse events just like a
            // recorder above the status bar. Both AX and AppKit must confirm
            // the recipient. Ordinary windows and same-app panels still block.
            int layer = [d[(id)kCGWindowLayer] intValue];
            pid_t owner = [d[(id)kCGWindowOwnerPID] intValue];
            if (systemCursor(d) || systemPlane(d, p) ||
                (owner != getpid() && layer >= 25) || floatingPanelNeedsProof(layer, owner, pid)) {
                verifyPoint = true;
                continue;
            }
            if ([d[(id)kCGWindowOwnerPID] intValue] == getpid()) {
                NSInteger wnum = [d[(id)kCGWindowNumber] integerValue];
                NSInteger knownOverlay = atomic_load(&overlayWindowNumber);
                if (knownOverlay > 0 && wnum == knownOverlay)
                    continue;
                __block BOOL through = NO;
                void (^inspect)(void) = ^{
                    NSWindow *w = [NSApp windowWithWindowNumber:wnum];
                    through = w && w.ignoresMouseEvents;
                };
                if (NSThread.isMainThread)
                    inspect();
                else
                    dispatch_sync(dispatch_get_main_queue(), inspect);
                if (through)
                    continue;
                return 3;
            }
            if ([d[(id)kCGWindowLayer] intValue] >= 0)
                return [d[(id)kCGWindowOwnerPID] intValue] == pid ? 4 : 5;
        }
        return 6;
    }
}
// A single accessibility edit avoids racing WebKit or Chrome when a textarea
// grows. Bind both the write and the readback to the focused Grok document.
int rd_grok_prompt(int pid, const uint16_t *chars, int count, bool insert) {
    @autoreleasepool {
        if (!atomic_load(&listening) ||
            NSWorkspace.sharedWorkspace.frontmostApplication.processIdentifier != pid)
            return -1;
        AXUIElementRef app = AXUIElementCreateApplication(pid);
        AXUIElementSetMessagingTimeout(app, 0.15);
        id field = attribute(app, @"AXFocusedUIElement"), window = attribute(app, @"AXFocusedWindow");
        CFRelease(app);
        if (!field || !window)
            return 0;
        if (![documentAddress((__bridge AXUIElementRef)window) isEqual:@"https://x.com/i/grok"])
            return -1;
        AXUIElementRef el = (__bridge AXUIElementRef)field;
        if (![validText(attribute(el, @"AXRole")) isEqual:@"AXTextArea"])
            return 0;
        NSString *label = validText(attribute(el, @"AXPlaceholderValue"));
        if (!label.length)
            label = validText(attribute(el, @"AXDescription"));
        if (!label.length)
            label = validText(attribute(el, @"AXTitle"));
        if (![label.lowercaseString containsString:@"ask"] &&
            ![label.lowercaseString containsString:@"grok"] &&
            ![label.lowercaseString containsString:@"what do you want to know"])
            return -1;
        NSString *prompt = [[NSString alloc] initWithCharacters:chars length:count];
        id current = attribute(el, @"AXValue");
        if (![current isKindOfClass:NSString.class])
            return 0;
        if (!insert)
            return [prompt isEqual:validText(current)] ? 1 : 0;
        if (validText(current).length)
            return -1;
        return 1;
    }
}
bool rd_text_focus(int pid, double x, double y) {
    @autoreleasepool {
        if (!atomic_load(&listening) ||
            NSWorkspace.sharedWorkspace.frontmostApplication.processIdentifier != pid)
            return false;
        AXUIElementRef app = AXUIElementCreateApplication(pid);
        AXUIElementSetMessagingTimeout(app, 0.1);
        id field = attribute(app, @"AXFocusedUIElement");
        CFRelease(app);
        if (!field)
            return false;
        AXUIElementRef el = (__bridge AXUIElementRef)field;
        static NSArray *focusAttrs;
        static NSSet *textRoles, *groupRoles;
        static dispatch_once_t focusOnce;
        dispatch_once(&focusOnce, ^{
            focusAttrs = @[ @"AXSubrole", @"AXRole", @"AXPosition", @"AXSize" ];
            textRoles = [NSSet setWithArray:@[ @"AXTextField", @"AXTextArea", @"AXComboBox", @"AXSearchField" ]];
            groupRoles = [NSSet setWithArray:@[ @"AXWebArea", @"AXGroup" ]];
        });
        CFArrayRef vals = NULL;
        if (AXUIElementCopyMultipleAttributeValues(el, (__bridge CFArrayRef)focusAttrs, 0, &vals) != kAXErrorSuccess || !vals)
            return false;
        NSArray *arr = CFBridgingRelease(vals);
        if (arr.count < 4)
            return false;
        if ([validText(arr[0]) isEqualToString:@"AXSecureTextField"])
            return false;
        NSString *role = validText(arr[1]);
        if ([textRoles containsObject:role])
            return true;
        if ([groupRoles containsObject:role]) {
            CGRect r = boundsOf(arr[2], arr[3]);
            return r.size.width > 1 && r.size.height > 1 && CGRectContainsPoint(r, CGPointMake(x, y));
        }
        return false;
    }
}
static bool post(CGEventRef e) {
    if (!e)
        return false;
    CGEventSetIntegerValueField(e, kCGEventSourceUserData, rdTag);
    CGEventPost(kCGHIDEventTap, e);
    CFRelease(e);
    return true;
}
bool rd_mouse(int kind, double x, double y, int count) {
    if (kind == 3) {
        CGEventRef e = CGEventCreateScrollWheelEvent(NULL, kCGScrollEventUnitLine, 1, count);
        if (e)
            CGEventSetLocation(e, CGPointMake(x, y));
        return post(e);
    }
    CGEventType type;
    CGMouseButton button = kCGMouseButtonLeft;
    switch (kind) {
        case 0: type = kCGEventLeftMouseDown; break;
        case 1: type = kCGEventLeftMouseUp; break;
        case 2: type = kCGEventLeftMouseDragged; break;
        case 4: type = kCGEventRightMouseDown; button = kCGMouseButtonRight; break;
        case 5: type = kCGEventRightMouseUp; button = kCGMouseButtonRight; break;
        case 6: type = kCGEventMouseMoved; break;
        default: return false;
    }
    CGEventRef e = CGEventCreateMouseEvent(NULL, type, CGPointMake(x, y), button);
    if (e && kind != 6)
        CGEventSetIntegerValueField(e, kCGMouseEventClickState, count);
    return post(e);
}
bool rd_scroll(double x, double y, int dy, int dx) {
    CGEventRef e = CGEventCreateScrollWheelEvent(NULL, kCGScrollEventUnitLine, 2, dy, dx);
    if (e)
        CGEventSetLocation(e, CGPointMake(x, y));
    return post(e);
}
bool rd_cursor_location(double *x, double *y) {
    if (!x || !y)
        return false;
    CGEventRef loc = CGEventCreate(NULL);
    if (!loc)
        return false;
    CGPoint p = CGEventGetLocation(loc);
    CFRelease(loc);
    *x = p.x;
    *y = p.y;
    return true;
}
bool rd_key(int code, bool command, const uint16_t *value, int length) {
    CGEventRef down = CGEventCreateKeyboardEvent(NULL, code, true);
    CGEventRef up = CGEventCreateKeyboardEvent(NULL, code, false);
    if (!down || !up) {
        if (down)
            CFRelease(down);
        if (up)
            CFRelease(up);
        return false;
    }
    CGEventSetFlags(down, command ? kCGEventFlagMaskCommand : 0);
    CGEventSetFlags(up, 0);
    if (length > 0) {
        CGEventKeyboardSetUnicodeString(down, length, value);
        CGEventKeyboardSetUnicodeString(up, length, value);
    }
    post(down);
    post(up);
    return true;
}
bool rd_key_flags(int code, uint64_t mask) {
    CGEventRef down = CGEventCreateKeyboardEvent(NULL, code, true);
    CGEventRef up = CGEventCreateKeyboardEvent(NULL, code, false);
    if (!down || !up) {
        if (down)
            CFRelease(down);
        if (up)
            CFRelease(up);
        return false;
    }
    CGEventFlags flags = 0;
    if (mask & 1ULL) flags |= kCGEventFlagMaskCommand;
    if (mask & 2ULL) flags |= kCGEventFlagMaskShift;
    if (mask & 4ULL) flags |= kCGEventFlagMaskAlternate;
    if (mask & 8ULL) flags |= kCGEventFlagMaskControl;
    CGEventSetFlags(down, flags);
    CGEventSetFlags(up, 0);
    post(down);
    post(up);
    return true;
}
static bool isSensitiveBundle(NSString *bundle) {
    if (!bundle.length)
        return false;
    NSString *lower = bundle.lowercaseString;
    return [lower isEqualToString:@"com.apple.securityagent"] ||
           [lower isEqualToString:@"com.apple.passwords"] ||
           [lower isEqualToString:@"com.apple.keychainaccess"];
}
// Pre-flight guard before direct Skydive pointer/scroll input at Quartz global (x, y).
// Returns: 0 = safe, 1 = Accessibility missing, 2 = over Hover's own interactive window,
// 3 = password manager / AXSecureTextField, 4 = Incognito-shielded private browser window.
int rd_skydive_point_guard(double x, double y) {
    @autoreleasepool {
        if (!AXIsProcessTrusted())
            return 1;
        CGPoint p = CGPointMake(x, y);
        for (NSDictionary *d in visibleWindows()) {
            if ([d[(id)kCGWindowAlpha] doubleValue] < 0.05 || !CGRectContainsPoint(windowRect(d), p))
                continue;
            if (systemCursor(d) || systemPlane(d, p))
                continue;
            pid_t pid = [d[(id)kCGWindowOwnerPID] intValue];
            if (pid == getpid()) {
                NSInteger wnum = [d[(id)kCGWindowNumber] integerValue];
                NSInteger knownOverlay = atomic_load(&overlayWindowNumber);
                if (knownOverlay > 0 && wnum == knownOverlay)
                    continue;
                __block BOOL through = NO;
                void (^inspect)(void) = ^{
                    NSWindow *w = [NSApp windowWithWindowNumber:wnum];
                    through = w && w.ignoresMouseEvents;
                };
                if (NSThread.isMainThread)
                    inspect();
                else
                    dispatch_sync(dispatch_get_main_queue(), inspect);
                if (through)
                    continue;
                return 2;
            }
            if ([d[(id)kCGWindowLayer] intValue] < 0)
                continue;
            NSRunningApplication *owner = [NSRunningApplication runningApplicationWithProcessIdentifier:pid];
            if (owner && isSensitiveBundle(owner.bundleIdentifier))
                return 3;
            CGRect r = windowRect(d);
            if (rd_window_private(pid, r.origin.x, r.origin.y, r.size.width, r.size.height))
                return 4;
            break;
        }
        AXUIElementRef sys = AXUIElementCreateSystemWide();
        if (sys) {
            AXUIElementSetMessagingTimeout(sys, 0.05);
            AXUIElementRef hit = NULL;
            if (AXUIElementCopyElementAtPosition(sys, (float)x, (float)y, &hit) == kAXErrorSuccess && hit) {
                bool sec = elementIsSecure(hit);
                CFRelease(hit);
                if (sec) {
                    CFRelease(sys);
                    return 3;
                }
            }
            CFRelease(sys);
        }
        return 0;
    }
}
// Pre-flight guard before direct Skydive typing or keyboard shortcuts.
// Returns: 0 = safe, 1 = Accessibility missing, 2 = Hover itself is frontmost,
// 3 = focused AXSecureTextField or password manager.
int rd_skydive_focus_guard(void) {
    @autoreleasepool {
        if (!AXIsProcessTrusted())
            return 1;
        NSRunningApplication *front = NSWorkspace.sharedWorkspace.frontmostApplication;
        if (front && front.processIdentifier == getpid())
            return 2;
        if (rd_focused_secure())
            return 3;
        return 0;
    }
}

static NSString *directLabel(AXUIElementRef el, BOOL editable) {
    // The value of a text field is the person's own writing. Leave it out.
    NSArray *names = editable ? @[@"AXTitle", @"AXDescription", @"AXPlaceholderValue", @"AXHelp"]
                              : @[@"AXTitle", @"AXDescription", @"AXValue", @"AXHelp"];
    for (NSString *name in names) {
        NSString *text = validText(attribute(el, name));
        if (text.length)
            return text;
    }
    if (editable)
        return @"";
    // Web buttons often keep their name in a child text element.
    NSMutableArray *queue = [NSMutableArray arrayWithObject:(__bridge id)el];
    NSMutableArray *words = [NSMutableArray new];
    for (NSUInteger i = 0; i < queue.count && i < 24 && words.count < 4; i++) {
        AXUIElementRef e = (__bridge AXUIElementRef)queue[i];
        if (i && [validText(attribute(e, @"AXRole")) isEqual:@"AXStaticText"]) {
            NSString *text = validText(attribute(e, @"AXValue"));
            if (text.length)
                [words addObject:text];
            continue;
        }
        id children = attribute(e, @"AXChildren");
        if ([children isKindOfClass:NSArray.class])
            for (id child in children)
                if (queue.count < 24)
                    [queue addObject:child];
    }
    return [words componentsJoinedByString:@" "];
}

// Name the control under a Quartz point, or the focused control, before a
// direct Skydive action. Reads one element and its close relatives only.
char *rd_skydive_target(bool pointed, double x, double y) {
    @autoreleasepool {
        if (!AXIsProcessTrusted())
            return NULL;
        AXUIElementRef sys = AXUIElementCreateSystemWide();
        if (!sys)
            return NULL;
        AXUIElementSetMessagingTimeout(sys, 0.08);
        id found = nil;
        if (pointed) {
            AXUIElementRef hit = NULL;
            if (AXUIElementCopyElementAtPosition(sys, (float)x, (float)y, &hit) == kAXErrorSuccess && hit)
                found = CFBridgingRelease(hit);
        } else {
            found = attribute(sys, @"AXFocusedUIElement");
        }
        CFRelease(sys);
        if (!found)
            return NULL;
        static NSSet *controls, *fields;
        static dispatch_once_t once;
        dispatch_once(&once, ^{
            controls = [NSSet setWithArray:@[
                @"AXButton", @"AXLink", @"AXMenuItem", @"AXMenuButton", @"AXPopUpButton", @"AXCheckBox",
                @"AXRadioButton", @"AXTab", @"AXMenuBarItem", @"AXDockItem", @"AXSwitch"
            ]];
            fields = [NSSet setWithArray:@[ @"AXTextField", @"AXTextArea", @"AXSearchField", @"AXComboBox" ]];
        });
        id chosen = found;
        id step = found;
        for (int depth = 0; depth < 6 && step; depth++) {
            NSString *role = validText(attribute((__bridge AXUIElementRef)step, @"AXRole"));
            if ([controls containsObject:role] || [fields containsObject:role]) {
                chosen = step;
                break;
            }
            if ([@[ @"AXWindow", @"AXWebArea", @"AXApplication" ] containsObject:role])
                break;
            step = attribute((__bridge AXUIElementRef)step, @"AXParent");
        }
        AXUIElementRef el = (__bridge AXUIElementRef)chosen;
        AXUIElementSetMessagingTimeout(el, 0.08);
        NSString *role = validText(attribute(el, @"AXRole"));
        if ([validText(attribute(el, @"AXSubrole")) isEqual:@"AXSearchField"])
            role = @"AXSearchField";
        BOOL editable = [fields containsObject:role];
        pid_t pid = 0;
        AXUIElementGetPid(el, &pid);
        NSString *app = [NSRunningApplication runningApplicationWithProcessIdentifier:pid].localizedName ?: @"";
        id window = attribute(el, @"AXWindow");
        NSString *title = window ? validText(attribute((__bridge AXUIElementRef)window, @"AXTitle")) : @"";
        id button = nil;
        if (!pointed) {
            // Return presses the default button of a sheet before its window's.
            id sheet = attribute(el, @"AXTopLevelUIElement");
            if (sheet)
                button = attribute((__bridge AXUIElementRef)sheet, @"AXDefaultButton");
            if (!button && window)
                button = attribute((__bridge AXUIElementRef)window, @"AXDefaultButton");
        }
        return encoded(@{
            @"app" : app,
            @"title" : title,
            @"role" : role,
            @"label" : directLabel(el, editable),
            @"default_button" : button ? directLabel((__bridge AXUIElementRef)button, NO) : @"",
            @"editable" : @(editable)
        });
    }
}

static BOOL focusedBrowserMatchesWindow(int pid, uint32_t wid, id focused) {
    NSDictionary *front = browserFront();
    if ([front[@"pid"] intValue] == pid && [front[@"id"] unsignedIntValue] == wid)
        return YES;
    // A browser popover can precede its focused window in the window list.
    // Resolve the captured window and require an unambiguous AX match.
    for (NSDictionary *entry in visibleWindows()) {
        if ([entry[(id)kCGWindowNumber] unsignedIntValue] != wid ||
            [entry[(id)kCGWindowOwnerPID] intValue] != pid) continue;
        NSDictionary *pinned = windowInfo(entry);
        if (!pinned) return NO;
        AXUIElementRef app = AXUIElementCreateApplication(pid);
        AXUIElementSetMessagingTimeout(app, .1);
        id expected = standardWindowForBounds(app, pinned);
        CFRelease(app);
        return [expected isEqual:focused];
    }
    return NO;
}

// Reuse the chrome tab group while the exact AX window stays focused.
// Closing tabs should never re-scan or read the selected web document.
static NSArray *focusedBrowserTabs(int pid, uint32_t wid, BOOL input) {
    static os_unfair_lock stripLock = OS_UNFAIR_LOCK_INIT;
    static id boundWindow, boundGroup;
    static pid_t boundPID;
    static uint32_t boundID;
    pid_t active = NSWorkspace.sharedWorkspace.frontmostApplication.processIdentifier;
    if ((active != pid && (active != getpid() || atomic_load(&lastExternalApp) != pid))
        || (input && !atomic_load(&listening))) return nil;
    AXUIElementRef app = AXUIElementCreateApplication(pid);
    AXUIElementSetMessagingTimeout(app, .1);
    id window = attribute(app, @"AXFocusedWindow");
    CFRelease(app);
    if (!window) return nil;
    AXUIElementRef focused = (__bridge AXUIElementRef)window;
    if (input && ([attribute(focused, @"AXModal") isEqual:@YES] || [attribute(focused, @"AXSheets") count]))
        return nil;

    os_unfair_lock_lock(&stripLock);
    id group = pid == boundPID && wid == boundID && [window isEqual:boundWindow] ? boundGroup : nil;
    os_unfair_lock_unlock(&stripLock);
    if (group) {
        NSArray *tabs = browserTabs((__bridge AXUIElementRef)group, nil);
        if (tabs.count) return tabs;
    }

    if (!focusedBrowserMatchesWindow(pid, wid, window)) return nil;
    NSRunningApplication *browser = [NSRunningApplication runningApplicationWithProcessIdentifier:pid];
    if (!isBrowserBundle(browser.bundleIdentifier)) return nil;
    if (atomic_load(&incognitoShieldOn) && browserWindowIsPrivate(focused)) return nil;

    NSMutableArray *queue = [NSMutableArray arrayWithObject:window];
    CFAbsoluteTime start = CFAbsoluteTimeGetCurrent();
    for (NSUInteger i = 0; i < queue.count && i < 320 && CFAbsoluteTimeGetCurrent() - start < .25; i++) {
        id node = queue[i];
        AXUIElementRef element = (__bridge AXUIElementRef)node;
        NSArray *values = browserAttributes(element);
        if (values.count != 3) continue;
        NSString *role = validText(values[0]);
        if ([role isEqual:@"AXWebArea"] || [role isEqual:@"AXToolbar"] || [role isEqual:@"AXMenuBar"] ||
            [role isEqual:@"AXTab"] || [role isEqual:@"AXRadioButton"]) continue;
        NSArray *children = [values[1] isKindOfClass:NSArray.class] ? values[1] : @[];
        if ([role isEqual:@"AXTabGroup"]) {
            NSArray *tabs = browserTabs(element, children);
            if (tabs.count) {
                os_unfair_lock_lock(&stripLock);
                boundPID = pid;
                boundID = wid;
                boundWindow = window;
                boundGroup = node;
                os_unfair_lock_unlock(&stripLock);
                return tabs;
            }
        }
        NSUInteger room = 480 - queue.count;
        [queue addObjectsFromArray:[children subarrayWithRange:NSMakeRange(0, MIN(room, children.count))]];
    }
    return nil;
}

// Only inspect Chrome's native tab strip. Page buttons, keyboard focus and
// tab positions are never used to select a tab for this operation.
char *rd_chrome_close_target(int pid, uint32_t wid, const char *name, void **button) {
    @autoreleasepool {
        NSRunningApplication *app = [NSRunningApplication runningApplicationWithProcessIdentifier:pid];
        if (![app.bundleIdentifier isEqual:@"com.google.Chrome"] || !name) return NULL;
        NSString *title = [NSString stringWithUTF8String:name];
        if (!title.length) return NULL;
        NSArray *tabs = focusedBrowserTabs(pid, wid, YES);
        if (tabs.count < 2 || tabs.count > 256) return NULL;
        NSArray *ids = browserTabIDs(tabs, YES);
        if (ids.count != tabs.count) return NULL;
        NSUInteger match = NSNotFound;
        for (NSUInteger i = 0; i < tabs.count; ++i) {
            AXUIElementRef tab = (__bridge AXUIElementRef)tabs[i];
            if (![attribute(tab, @"AXSubrole") isEqual:@"AXTabButton"]) return NULL;
            id label = attribute(tab, @"AXTitle");
            if (![label isKindOfClass:NSString.class] || ![label length]) return NULL;
            if ([title caseInsensitiveCompare:label] == NSOrderedSame) {
                if (match != NSNotFound) return NULL;
                match = i;
            }
        }
        if (match == NSNotFound) return NULL;
        AXUIElementRef tab = (__bridge AXUIElementRef)tabs[match];
        NSArray *children = attribute(tab, @"AXChildren");
        if (![children isKindOfClass:NSArray.class]) return NULL;
        id close = nil;
        for (id child in children) {
            if (CFGetTypeID((__bridge CFTypeRef)child) != AXUIElementGetTypeID()) return NULL;
            AXUIElementRef item = (__bridge AXUIElementRef)child;
            if (![attribute(item, @"AXRole") isEqual:@"AXButton"] ||
                ![attribute(item, @"AXTitle") isEqual:@"Close"]) continue;
            if (close || ![attribute(item, @"AXEnabled") isEqual:@YES]) return NULL;
            close = child;
        }
        if (!close) return NULL;
        CGRect rect = axBounds((__bridge AXUIElementRef)close);
        if (CGRectIsEmpty(rect) || !CGRectContainsRect(axBounds(tab), rect)) return NULL;
        char *data = encoded(@{@"tab":ids[match], @"ids":ids, @"rect":box(rect)});
        if (data && button) *button = (__bridge_retained void *)close;
        return data;
    }
}

// Consume the retained reference even if the Rust interlock rejected input.
bool rd_finish_chrome_close(void *button, int pid, bool press) {
    @autoreleasepool {
        id item = CFBridgingRelease(button);
        return press && item && atomic_load(&listening) &&
               NSWorkspace.sharedWorkspace.frontmostApplication.processIdentifier == pid &&
               AXUIElementPerformAction((__bridge AXUIElementRef)item, kAXPressAction) == kAXErrorSuccess;
    }
}

char *rd_browser_tab_strip(int pid, uint32_t wid) {
    @autoreleasepool {
        NSArray *tabs = focusedBrowserTabs(pid, wid, NO);
        return tabs.count ? encoded(browserTabIDs(tabs, YES)) : NULL;
    }
}

static id browserTabForClose(int pid, uint32_t wid, uint64_t tabID) {
    if (!tabID) return nil;
    NSArray *tabs = focusedBrowserTabs(pid, wid, YES);
    if (tabs.count < 2) return nil;
    NSArray *ids = browserTabIDs(tabs, NO);
    NSUInteger index = [ids indexOfObject:@(tabID)];
    if (index == NSNotFound || [ids indexOfObject:@(tabID) inRange:NSMakeRange(index + 1, ids.count - index - 1)] != NSNotFound)
        return nil;
    return tabs[index];
}

static BOOL browserTabSelected(id tab) {
    if (!tab) return NO;
    AXUIElementRef element = (__bridge AXUIElementRef)tab;
    return [attribute(element, @"AXValue") isEqual:@YES] ||
           [attribute(element, @"AXSelected") isEqual:@YES];
}

bool rd_select_browser_tab_for_close(int pid, uint32_t wid, uint64_t tabID) {
    @autoreleasepool {
        id tab = browserTabForClose(pid, wid, tabID);
        if (!tab) return false;
        pid_t active = NSWorkspace.sharedWorkspace.frontmostApplication.processIdentifier;
        if (active == getpid()) {
            NSRunningApplication *browser = [NSRunningApplication runningApplicationWithProcessIdentifier:pid];
            if (![browser activateWithOptions:0]) return false;
            for (unsigned i = 0; i < 24 && NSWorkspace.sharedWorkspace.frontmostApplication.processIdentifier == getpid(); i++)
                usleep(12000);
            tab = browserTabForClose(pid, wid, tabID);
            if (!tab) return false;
        }
        if (NSWorkspace.sharedWorkspace.frontmostApplication.processIdentifier != pid) return false;
        if (!browserTabSelected(tab) &&
            AXUIElementPerformAction((__bridge AXUIElementRef)tab, kAXPressAction) != kAXErrorSuccess)
            return false;
        for (unsigned i = 0; i < 16; i++) {
            if (NSWorkspace.sharedWorkspace.frontmostApplication.processIdentifier != pid) return false;
            if (browserTabSelected(tab)) return true;
            usleep(10000);
        }
        return false;
    }
}

bool rd_verify_selected_browser_tab(int pid, uint32_t wid, uint64_t tabID) {
    @autoreleasepool {
        id tab = browserTabForClose(pid, wid, tabID);
        if (!browserTabSelected(tab)) return false;
        return NSWorkspace.sharedWorkspace.frontmostApplication.processIdentifier == pid;
    }
}

static NSURL *findAppURL(NSString *name) {
    NSString *clean = [name stringByTrimmingCharactersInSet:NSCharacterSet.whitespaceAndNewlineCharacterSet];
    if (!clean.length) return nil;
    NSFileManager *fm = NSFileManager.defaultManager;
    NSString *withExt = [clean.lowercaseString hasSuffix:@".app"] ? clean : [clean stringByAppendingString:@".app"];
    NSArray<NSString *> *roots = @[
        @"/Applications",
        @"/System/Applications",
        @"/System/Applications/Utilities",
        [NSHomeDirectory() stringByAppendingPathComponent:@"Applications"],
        @"/System/Library/CoreServices/Applications"
    ];
    for (NSString *root in roots) {
        NSString *direct = [root stringByAppendingPathComponent:withExt];
        if ([fm fileExistsAtPath:direct])
            return [NSURL fileURLWithPath:direct];
    }
    for (NSRunningApplication *app in NSWorkspace.sharedWorkspace.runningApplications) {
        if (app.localizedName && [app.localizedName caseInsensitiveCompare:clean] == NSOrderedSame && app.bundleURL)
            return app.bundleURL;
    }
    return nil;
}
bool rd_open_browser_tab(int pid, uint32_t wid, const char *urlStr) {
    @autoreleasepool {
        pid_t active = NSWorkspace.sharedWorkspace.frontmostApplication.processIdentifier;
        NSDictionary *front = browserFront();
        if ((active != pid && active != getpid()) || [front[@"pid"] intValue] != pid ||
            [front[@"id"] unsignedIntValue] != wid) return false;
        NSRunningApplication *browser = [NSRunningApplication runningApplicationWithProcessIdentifier:pid];
        NSURL *app = browser.bundleURL;
        NSURL *url = [NSURL URLWithString:[NSString stringWithUTF8String:urlStr]];
        if (!url || !app || !isBrowserBundle(browser.bundleIdentifier) ||
            [NSRunningApplication runningApplicationsWithBundleIdentifier:browser.bundleIdentifier].count != 1)
            return false;
        dispatch_semaphore_t completion = dispatch_semaphore_create(0);
        __block BOOL opened = NO;
        [NSWorkspace.sharedWorkspace openURLs:@[url] withApplicationAtURL:app
                                configuration:[NSWorkspaceOpenConfiguration configuration]
                            completionHandler:^(NSRunningApplication *target, NSError *error) {
                                opened = !error && target.processIdentifier == pid;
                                dispatch_semaphore_signal(completion);
                            }];
        // A delayed callback can still open the tab. Never retry the request.
        if (dispatch_semaphore_wait(completion, dispatch_time(DISPATCH_TIME_NOW, 2 * NSEC_PER_SEC)))
            return false;
        return opened;
    }
}
bool rd_open_url(const char *urlStr, const char *appName, bool background) {
    @autoreleasepool {
        NSURL *target = [NSURL URLWithString:[NSString stringWithUTF8String:urlStr]];
        if (!target) return false;
        if (!appName || !appName[0]) {
            if (!background)
                return [NSWorkspace.sharedWorkspace openURL:target];
            NSURL *defaultApp = [NSWorkspace.sharedWorkspace URLForApplicationToOpenURL:target];
            if (!defaultApp) return false;
            NSWorkspaceOpenConfiguration *cfg = [NSWorkspaceOpenConfiguration configuration];
            cfg.activates = NO;
            dispatch_semaphore_t sem = dispatch_semaphore_create(0);
            __block BOOL ok = NO;
            [NSWorkspace.sharedWorkspace openURLs:@[target]
                             withApplicationAtURL:defaultApp
                                    configuration:cfg
                                completionHandler:^(NSRunningApplication *a, NSError *e) {
                                    ok = (e == nil && a != nil);
                                    dispatch_semaphore_signal(sem);
                                }];
            dispatch_semaphore_wait(sem, dispatch_time(DISPATCH_TIME_NOW, 3 * NSEC_PER_SEC));
            return ok;
        }
        NSURL *appURL = findAppURL([NSString stringWithUTF8String:appName]);
        if (!appURL) return false;
        NSWorkspaceOpenConfiguration *cfg = [NSWorkspaceOpenConfiguration configuration];
        cfg.activates = !background;
        dispatch_semaphore_t sem = dispatch_semaphore_create(0);
        __block BOOL ok = NO;
        [NSWorkspace.sharedWorkspace openURLs:@[target]
                         withApplicationAtURL:appURL
                                configuration:cfg
                            completionHandler:^(NSRunningApplication *a, NSError *e) {
                                ok = (e == nil && a != nil);
                                dispatch_semaphore_signal(sem);
                            }];
        dispatch_semaphore_wait(sem, dispatch_time(DISPATCH_TIME_NOW, 3 * NSEC_PER_SEC));
        return ok;
    }
}
bool rd_open_app(const char *appName) {
    @autoreleasepool {
        NSString *name = [NSString stringWithUTF8String:appName];
        for (NSRunningApplication *app in NSWorkspace.sharedWorkspace.runningApplications) {
            if (app.localizedName && [app.localizedName caseInsensitiveCompare:name] == NSOrderedSame &&
                app.activationPolicy == NSApplicationActivationPolicyRegular) {
                if ([app activateWithOptions:0])
                    return true;
            }
        }
        NSURL *appURL = findAppURL(name);
        if (!appURL) return false;
        NSWorkspaceOpenConfiguration *cfg = [NSWorkspaceOpenConfiguration configuration];
        cfg.activates = YES;
        dispatch_semaphore_t sem = dispatch_semaphore_create(0);
        __block BOOL ok = NO;
        [NSWorkspace.sharedWorkspace openApplicationAtURL:appURL
                                            configuration:cfg
                                        completionHandler:^(NSRunningApplication *a, NSError *e) {
                                            ok = (e == nil && a != nil);
                                            dispatch_semaphore_signal(sem);
                                        }];
        dispatch_semaphore_wait(sem, dispatch_time(DISPATCH_TIME_NOW, 3 * NSEC_PER_SEC));
        return ok;
    }
}
bool rd_hide_app(const char *appName) {
    @autoreleasepool {
        NSString *name = [NSString stringWithUTF8String:appName];
        for (NSRunningApplication *app in NSWorkspace.sharedWorkspace.runningApplications) {
            if (app.localizedName && [app.localizedName caseInsensitiveCompare:name] == NSOrderedSame) {
                return [app hide];
            }
        }
        return false;
    }
}
static BOOL isProtectedQuitName(NSString *needle) {
    static NSSet<NSString *> *blocked;
    static dispatch_once_t once;
    dispatch_once(&once, ^{
        blocked = [NSSet setWithArray:@[
            @"hover",
            @"reflexdesk",
            @"app.reflexdesk.desktop",
            @"finder",
            @"com.apple.finder",
            @"dock",
            @"com.apple.dock",
            @"windowserver",
            @"window server",
            @"windowmanager",
            @"com.apple.windowmanager",
            @"loginwindow",
            @"com.apple.loginwindow",
            @"systemuiserver",
            @"com.apple.systemuiserver",
            @"control center",
            @"controlcenter",
            @"com.apple.controlcenter",
        ]];
    });
    if ([blocked containsObject:needle]) return YES;
    NSRunningApplication *selfApp = NSRunningApplication.currentApplication;
    if (selfApp.localizedName && [selfApp.localizedName.lowercaseString isEqualToString:needle])
        return YES;
    if (selfApp.bundleIdentifier && [selfApp.bundleIdentifier.lowercaseString isEqualToString:needle])
        return YES;
    return NO;
}
static BOOL isProtectedRunningApp(NSRunningApplication *app) {
    if (!app) return YES;
    pid_t pid = app.processIdentifier;
    if (pid <= 0 || pid == getpid() || pid == NSRunningApplication.currentApplication.processIdentifier)
        return YES;
    NSString *selfBundle = NSRunningApplication.currentApplication.bundleIdentifier;
    if (selfBundle.length && app.bundleIdentifier &&
        [app.bundleIdentifier caseInsensitiveCompare:selfBundle] == NSOrderedSame)
        return YES;
    if (app.bundleIdentifier && isProtectedQuitName(app.bundleIdentifier.lowercaseString))
        return YES;
    if (app.localizedName && isProtectedQuitName(app.localizedName.lowercaseString))
        return YES;
    return NO;
}
static NSSet<NSString *> *quitTargetNames(NSString *clean) {
    NSString *needle = clean.lowercaseString;
    NSMutableSet<NSString *> *targets = [NSMutableSet setWithObject:needle];
    if ([needle isEqualToString:@"system settings"] ||
        [needle isEqualToString:@"system preferences"] ||
        [needle isEqualToString:@"systempreferences"] ||
        [needle isEqualToString:@"com.apple.systempreferences"]) {
        [targets addObjectsFromArray:@[
            @"system settings",
            @"system preferences",
            @"systempreferences",
            @"com.apple.systempreferences",
        ]];
    }
    return targets;
}
static BOOL runningAppMatchesTargets(NSRunningApplication *app, NSSet<NSString *> *targets) {
    if (app.localizedName && [targets containsObject:app.localizedName.lowercaseString])
        return YES;
    if (app.bundleIdentifier) {
        NSString *bid = app.bundleIdentifier.lowercaseString;
        if ([targets containsObject:bid]) return YES;
        NSRange dot = [bid rangeOfString:@"." options:NSBackwardsSearch];
        if (dot.location != NSNotFound && dot.location + 1 < bid.length) {
            NSString *tail = [bid substringFromIndex:dot.location + 1];
            if (tail.length >= 2 && [targets containsObject:tail]) return YES;
        }
    }
    if (app.bundleURL) {
        NSString *stem = app.bundleURL.lastPathComponent.stringByDeletingPathExtension.lowercaseString;
        if (stem.length && [targets containsObject:stem]) return YES;
        NSBundle *bundle = [NSBundle bundleWithURL:app.bundleURL];
        for (NSDictionary *info in @[ bundle.localizedInfoDictionary ?: @{}, bundle.infoDictionary ?: @{} ]) {
            for (NSString *key in @[ @"CFBundleDisplayName", @"CFBundleName" ]) {
                id val = info[key];
                if ([val isKindOfClass:NSString.class] && [targets containsObject:((NSString *)val).lowercaseString])
                    return YES;
            }
        }
    }
    return NO;
}
static BOOL runningAppTerminated(NSRunningApplication *app) {
    if (!app || app.terminated) return YES;
    pid_t pid = app.processIdentifier;
    if (pid <= 0) return YES;
    if ([NSRunningApplication runningApplicationWithProcessIdentifier:pid] == nil) return YES;
    if (kill(pid, 0) != 0 && errno == ESRCH) return YES;
    return NO;
}
// Returns: 1 = terminated, 0 = not running, -1 = refused/protected, -2 = still open / refused quit
int rd_quit_app(const char *appName) {
    @autoreleasepool {
        if (!appName || !appName[0]) return 0;
        NSString *raw = [NSString stringWithUTF8String:appName];
        if (!raw) return 0;
        NSString *clean = [raw stringByTrimmingCharactersInSet:NSCharacterSet.whitespaceAndNewlineCharacterSet];
        if (!clean.length) return 0;
        if ([clean.lowercaseString hasSuffix:@".app"] && clean.length > 4)
            clean = [clean substringToIndex:clean.length - 4];
        NSString *needle = clean.lowercaseString;
        if (isProtectedQuitName(needle)) return -1;
        NSSet<NSString *> *targets = quitTargetNames(clean);
        NSMutableArray<NSRunningApplication *> *matches = [NSMutableArray new];
        BOOL sawNonRegular = NO;
        for (NSRunningApplication *app in NSWorkspace.sharedWorkspace.runningApplications) {
            if (app.terminated) continue;
            if (!runningAppMatchesTargets(app, targets)) continue;
            if (app.activationPolicy != NSApplicationActivationPolicyRegular) {
                sawNonRegular = YES;
                continue;
            }
            if (isProtectedRunningApp(app)) return -1;
            [matches addObject:app];
        }
        if (!matches.count) return sawNonRegular ? -1 : 0;
        for (NSRunningApplication *app in matches) {
            if (runningAppTerminated(app)) continue;
            if (![app terminate] && !runningAppTerminated(app)) return -2;
        }
        BOOL allTerminated = NO;
        for (int i = 0; i <= 30; i++) {
            allTerminated = YES;
            for (NSRunningApplication *app in matches) {
                if (!runningAppTerminated(app)) {
                    allTerminated = NO;
                    break;
                }
            }
            if (allTerminated) break;
            if (i < 30) usleep(50 * 1000);
        }
        return allTerminated ? 1 : -2;
    }
}
// mode: 0 = set mute (percent != 0 -> muted), 1 = set absolute percent (0..100), 2 = step delta (percent = -10..+10)
int rd_set_volume(int mode, int value) {
    AudioObjectID device = kAudioObjectUnknown;
    UInt32 size = sizeof(device);
    AudioObjectPropertyAddress defaultAddr = {
        kAudioHardwarePropertyDefaultOutputDevice,
        kAudioObjectPropertyScopeGlobal,
        kAudioObjectPropertyElementMain
    };
    if (AudioObjectGetPropertyData(kAudioObjectSystemObject, &defaultAddr, 0, NULL, &size, &device) != noErr ||
        device == kAudioObjectUnknown)
        return -1;
    if (mode == 0) {
        UInt32 muted = value ? 1 : 0;
        AudioObjectPropertyAddress muteAddr = {
            kAudioDevicePropertyMute,
            kAudioDevicePropertyScopeOutput,
            kAudioObjectPropertyElementMain
        };
        if (AudioObjectHasProperty(device, &muteAddr)) {
            if (AudioObjectSetPropertyData(device, &muteAddr, 0, NULL, sizeof(muted), &muted) == noErr)
                return (int)muted;
        }
        return -1;
    }
    AudioObjectPropertyAddress volAddr = {
        kAudioHardwareServiceDeviceProperty_VirtualMainVolume,
        kAudioDevicePropertyScopeOutput,
        kAudioObjectPropertyElementMain
    };
    if (!AudioObjectHasProperty(device, &volAddr))
        return -1;
    Float32 current = 0.5f;
    UInt32 vsize = sizeof(current);
    AudioObjectGetPropertyData(device, &volAddr, 0, NULL, &vsize, &current);
    Float32 next = mode == 1
        ? ((Float32)MAX(0, MIN(100, value)) / 100.0f)
        : MAX(0.0f, MIN(1.0f, current + ((Float32)value / 100.0f)));
    if (AudioObjectSetPropertyData(device, &volAddr, 0, NULL, sizeof(next), &next) != noErr)
        return -1;
    if (next > 0.0f) {
        UInt32 unmute = 0;
        AudioObjectPropertyAddress muteAddr = {
            kAudioDevicePropertyMute,
            kAudioDevicePropertyScopeOutput,
            kAudioObjectPropertyElementMain
        };
        if (AudioObjectHasProperty(device, &muteAddr))
            AudioObjectSetPropertyData(device, &muteAddr, 0, NULL, sizeof(unmute), &unmute);
    }
    return (int)roundf(next * 100.0f);
}
// action: 1=left, 2=right, 3=maximize, 4=center, 5=minimize, 6=move_display
bool rd_window_action(int pid, uint32_t wid, int action, uint32_t targetDisplay) {
    @autoreleasepool {
        if (!AXIsProcessTrusted() || pid <= 0 || !wid)
            return false;
        NSDictionary *front = top();
        if ([front[@"id"] unsignedIntValue] != wid || [front[@"pid"] intValue] != pid) return false;
        AXUIElementRef app = AXUIElementCreateApplication(pid);
        AXUIElementSetMessagingTimeout(app, .12);
        id target = standardWindowForBounds(app, front);
        if (!target || [top()[@"id"] unsignedIntValue] != wid) { CFRelease(app); return false; }
        AXUIElementRef window = (__bridge AXUIElementRef)target;
        if (action == 5) {
            bool ok = AXUIElementSetAttributeValue(window, kAXMinimizedAttribute, kCFBooleanTrue) == kAXErrorSuccess;
            CFRelease(app);
            return ok;
        }
        CGRect bounds = axBounds(window);
        if (CGRectIsEmpty(bounds)) { CFRelease(app); return false; }
        CGDirectDisplayID disp = targetDisplay ? targetDisplay : displayForRect(bounds);
        if (!disp) disp = CGMainDisplayID();
        __block CGRect work = CGRectNull;
        onMain(^{
            CGFloat mainH = CGRectGetHeight(CGDisplayBounds(CGMainDisplayID()));
            for (NSScreen *screen in NSScreen.screens) {
                if (screenID(screen) != disp) continue;
                NSRect usable = screen.visibleFrame;
                work = CGRectMake(NSMinX(usable), mainH - NSMaxY(usable), NSWidth(usable), NSHeight(usable));
                break;
            }
        });
        if (CGRectIsNull(work)) { CFRelease(app); return false; }
        CGPoint pos = bounds.origin;
        CGSize sz = bounds.size;
        bool setSize = true;
        if (action == 1) {
            pos = work.origin;
            sz = CGSizeMake(floor(work.size.width / 2.0), work.size.height);
        } else if (action == 2) {
            double half = floor(work.size.width / 2.0);
            pos = CGPointMake(work.origin.x + half, work.origin.y);
            sz = CGSizeMake(work.size.width - half, work.size.height);
        } else if (action == 3) {
            pos = work.origin;
            sz = work.size;
        } else if (action == 4 || action == 6) {
            double clampedW = MIN(sz.width, work.size.width);
            double clampedH = MIN(sz.height, work.size.height);
            pos = CGPointMake(work.origin.x + MAX(0, (work.size.width - clampedW) / 2.0),
                              work.origin.y + MAX(0, (work.size.height - clampedH) / 2.0));
            setSize = (clampedW < sz.width || clampedH < sz.height);
            sz = CGSizeMake(clampedW, clampedH);
        } else {
            CFRelease(app);
            return false;
        }
        AXValueRef posVal = AXValueCreate(kAXValueCGPointType, &pos);
        bool ok = posVal && AXUIElementSetAttributeValue(window, kAXPositionAttribute, posVal) == kAXErrorSuccess;
        if (posVal) CFRelease(posVal);
        if (ok && setSize) {
            AXValueRef szVal = AXValueCreate(kAXValueCGSizeType, &sz);
            ok = szVal && AXUIElementSetAttributeValue(window, kAXSizeAttribute, szVal) == kAXErrorSuccess;
            if (szVal) CFRelease(szVal);
        }
        CFRelease(app);
        return ok;
    }
}
