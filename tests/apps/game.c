/* A window that records relative pointer motion and how long W stays down. */
#include <SDL2/SDL.h>
#include <stdio.h>

int main(int argc, char **argv) {
    FILE *log = argc > 1 ? fopen(argv[1], "w") : stdout;
    if (!log) return 1;
    if (SDL_Init(SDL_INIT_VIDEO) != 0) {
        fprintf(log, "SDL %s\n", SDL_GetError());
        return 1;
    }
    fprintf(log, "driver %s\n", SDL_GetCurrentVideoDriver());
    SDL_Window *window = SDL_CreateWindow("TulpaGame", SDL_WINDOWPOS_UNDEFINED, SDL_WINDOWPOS_UNDEFINED, 640, 480, SDL_WINDOW_SHOWN | SDL_WINDOW_RESIZABLE);
    if (!window) {
        fprintf(log, "window %s\n", SDL_GetError());
        return 1;
    }
    SDL_Renderer *renderer = SDL_CreateRenderer(window, -1, SDL_RENDERER_SOFTWARE);
    if (!renderer) {
        fprintf(log, "renderer %s\n", SDL_GetError());
        return 1;
    }
    SDL_SetRenderDrawColor(renderer, 20, 40, 80, 255);
    SDL_RenderClear(renderer);
    SDL_RenderPresent(renderer);
    SDL_ShowWindow(window);
    int wx = 0, wy = 0;
    SDL_GetWindowPosition(window, &wx, &wy);
    fprintf(log, "window at %d %d\n", wx, wy);
    if (SDL_SetRelativeMouseMode(SDL_TRUE) != 0) {
        fprintf(log, "RELATIVE unsupported %s\n", SDL_GetError());
    } else {
        fprintf(log, "RELATIVE on\n");
    }
    fflush(log);
    Uint32 down = 0;
    for (;;) {
        SDL_Event event;
        while (SDL_PollEvent(&event)) {
            if (event.type == SDL_QUIT) goto done;
            if (event.type == SDL_KEYDOWN && event.key.keysym.sym == SDLK_w && !event.key.repeat) {
                down = event.key.timestamp;
                fprintf(log, "W down\n");
            }
            if (event.type == SDL_KEYUP && event.key.keysym.sym == SDLK_w) {
                fprintf(log, "W up %u\n", event.key.timestamp - down);
            }
            if (event.type == SDL_MOUSEMOTION && (event.motion.xrel || event.motion.yrel)) {
                fprintf(log, "REL %d %d\n", event.motion.xrel, event.motion.yrel);
            }
            if (event.type == SDL_MOUSEBUTTONDOWN) {
                fprintf(log, "CLICK %d\n", event.button.button);
            }
        }
        SDL_Delay(8);
        fflush(log);
    }
done:
    fclose(log);
    SDL_Quit();
    return 0;
}
