#include "painter.h"

#include <QQmlExtensionPlugin>
#include <QtQml/qqml.h>

#include <cerrno>
#include <sys/socket.h>
#include <unistd.h>

/* In src/lib.rs. Takes the socket, and closes it when the painter ends. */
extern "C" bool light_wallpaper_start(int socket);

Painter::~Painter() {
    stop();
}

void Painter::setRunning(bool running) {
    if (running == this->running()) return;
    if (!running) stop();
    else if (!start()) return;
    emit runningChanged();
}

bool Painter::start() {
    int ends[2];
    if (socketpair(AF_UNIX, SOCK_STREAM | SOCK_CLOEXEC, 0, ends) != 0) return false;
    if (!light_wallpaper_start(ends[1])) {
        close(ends[0]);
        return false;
    }
    m_socket = ends[0];
    m_notifier = std::make_unique<QSocketNotifier>(m_socket, QSocketNotifier::Read);
    connect(m_notifier.get(), &QSocketNotifier::activated, this, &Painter::hear);
    return true;
}

void Painter::stop() {
    if (m_socket < 0) return;
    /* This can come from the notifier's own signal. */
    m_notifier->setEnabled(false);
    m_notifier.release()->deleteLater();
    close(m_socket);
    m_socket = -1;
    m_heard.clear();
}

void Painter::write(const QString &text) {
    const QByteArray bytes = text.toUtf8();
    qsizetype done = 0;
    while (m_socket >= 0 && done < bytes.size()) {
        const ssize_t length = send(m_socket, bytes.constData() + done, bytes.size() - done, MSG_NOSIGNAL);
        if (length > 0) done += length;
        /* The painter has gone. hear() is about to find out. */
        else if (errno != EINTR) return;
    }
}

void Painter::hear() {
    char bytes[4096];
    const ssize_t length = recv(m_socket, bytes, sizeof(bytes), MSG_DONTWAIT);
    if (length < 0 && (errno == EINTR || errno == EAGAIN)) return;
    if (length <= 0) {
        stop();
        emit runningChanged();
        return;
    }
    m_heard.append(bytes, length);
    for (qsizetype end; (end = m_heard.indexOf('\n')) >= 0;) {
        const QString line = QString::fromUtf8(m_heard.first(end));
        m_heard.remove(0, end + 1);
        emit said(line);
    }
}

class LightWallpaperPlugin : public QQmlExtensionPlugin {
    Q_OBJECT
    Q_PLUGIN_METADATA(IID QQmlExtensionInterface_iid)

public:
    void registerTypes(const char *uri) override {
        qmlRegisterType<Painter>(uri, 1, 0, "Painter");
    }
};

#include "painter.moc"
