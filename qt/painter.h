#pragma once

#include <QByteArray>
#include <QObject>
#include <QSocketNotifier>
#include <QString>
#include <memory>

/* The painter's thread, as something QML can start, talk to and hear from. */
class Painter : public QObject {
    Q_OBJECT
    Q_PROPERTY(bool running READ running WRITE setRunning NOTIFY runningChanged)

public:
    using QObject::QObject;
    ~Painter() override;

    bool running() const { return m_socket >= 0; }
    void setRunning(bool running);

    Q_INVOKABLE void write(const QString &text);

signals:
    void runningChanged();
    void said(const QString &line);

private:
    bool start();
    void stop();
    void hear();

    int m_socket = -1;
    std::unique_ptr<QSocketNotifier> m_notifier;
    QByteArray m_heard;
};
